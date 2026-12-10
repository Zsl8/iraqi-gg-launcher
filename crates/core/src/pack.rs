//! Turn a folder into chunks in the store + a list of [`FileEntry`].

use crate::{chunk_path, manifest::*, paths, CHUNK_AVG, CHUNK_MAX, CHUNK_MIN, DELETE_LIST};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

#[derive(Default, Debug)]
pub struct PackProgress {
    pub files_total: AtomicU64,
    pub files_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub bytes_done: AtomicU64,
    /// Chunks that did not exist in the store before this pack.
    pub chunks_new: AtomicU64,
    /// Stored (compressed) bytes written for new chunks.
    pub bytes_new: AtomicU64,
    /// Raw bytes covered by chunks that already existed (dedupe against older builds).
    pub bytes_reused: AtomicU64,
}

pub struct SourceFile {
    pub abs: PathBuf,
    pub rel: String,
    pub size: u64,
}

/// List every regular file in `src` (excluding the overlay delete list).
pub fn scan(src: &Path) -> Result<Vec<SourceFile>> {
    let mut out = Vec::new();
    for e in walkdir::WalkDir::new(src).follow_links(false) {
        let e = e?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel_path = e.path().strip_prefix(src)?;
        let rel = paths::to_manifest_path(rel_path)
            .with_context(|| format!("unsupported file name: {}", rel_path.display()))?;
        if rel == DELETE_LIST {
            continue;
        }
        out.push(SourceFile { abs: e.path().to_path_buf(), rel, size: e.metadata()?.len() });
    }
    Ok(out)
}

/// Paths listed in `<src>/.iraqi-delete` (blank lines and `#` comments ignored).
pub fn read_delete_list(src: &Path) -> Result<Vec<String>> {
    let p = src.join(DELETE_LIST);
    if !p.exists() {
        return Ok(vec![]);
    }
    Ok(fs::read_to_string(p)?
        .lines()
        .map(|l| l.trim().replace('\\', "/"))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect())
}

/// Chunk every file of `src` into `store`. Existing chunks are not rewritten.
pub fn pack_dir(src: &Path, store: &Path, progress: &PackProgress, cancel: &AtomicBool) -> Result<Vec<FileEntry>> {
    let files = scan(src)?;
    progress.files_total.store(files.len() as u64, Relaxed);
    progress.bytes_total.store(files.iter().map(|f| f.size).sum(), Relaxed);
    // Big files first so the tail of the job is not one huge file on one thread.
    let mut files = files;
    files.sort_by(|a, b| b.size.cmp(&a.size));
    let entries: Result<Vec<FileEntry>> = files
        .par_iter()
        .map(|f| {
            let e = pack_file(f, store, progress, cancel).with_context(|| format!("packing {}", f.rel))?;
            progress.files_done.fetch_add(1, Relaxed);
            Ok(e)
        })
        .collect();
    entries
}

const BATCH: usize = 8;

fn pack_file(f: &SourceFile, store: &Path, progress: &PackProgress, cancel: &AtomicBool) -> Result<FileEntry> {
    let file = fs::File::open(&f.abs)?;
    let mut file_hasher = blake3::Hasher::new();
    let mut chunks = Vec::new();
    let reader = HashingReader { inner: BufReader::with_capacity(1 << 20, file), hasher: &mut file_hasher };
    let cdc = fastcdc::v2020::StreamCDC::new(reader, CHUNK_MIN, CHUNK_AVG, CHUNK_MAX);
    let mut batch: Vec<Vec<u8>> = Vec::with_capacity(BATCH);
    let flush = |batch: &mut Vec<Vec<u8>>, chunks: &mut Vec<ChunkRef>| -> Result<()> {
        let refs: Result<Vec<ChunkRef>> = batch.par_iter().map(|d| store_chunk(store, d, progress)).collect();
        chunks.extend(refs?);
        for d in batch.iter() {
            progress.bytes_done.fetch_add(d.len() as u64, Relaxed);
        }
        batch.clear();
        Ok(())
    };
    for c in cdc {
        if cancel.load(Relaxed) {
            anyhow::bail!("cancelled");
        }
        let c = c.map_err(|e| anyhow::anyhow!("chunker: {e:?}"))?;
        batch.push(c.data);
        if batch.len() == BATCH {
            flush(&mut batch, &mut chunks)?;
        }
    }
    flush(&mut batch, &mut chunks)?;
    let size: u64 = chunks.iter().map(|c| c.size() as u64).sum();
    anyhow::ensure!(size == f.size, "file changed while packing ({} != {})", size, f.size);
    Ok(FileEntry { path: f.rel.clone(), size, hash: Hash32(*file_hasher.finalize().as_bytes()), chunks })
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Hash + (maybe) compress + write a chunk if the store does not have it yet.
pub fn store_chunk(store: &Path, data: &[u8], progress: &PackProgress) -> Result<ChunkRef> {
    let hash = Hash32::of(data);
    let path = store.join(chunk_path(&hash));
    if let Ok(meta) = fs::metadata(&path) {
        progress.bytes_reused.fetch_add(data.len() as u64, Relaxed);
        return Ok(ChunkRef(hash, data.len() as u32, meta.len() as u32));
    }
    let compressed = zstd::bulk::compress(data, 3)?;
    let body: &[u8] = if compressed.len() < data.len() { &compressed } else { data };
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension(format!("{}.tmp", TMP_COUNTER.fetch_add(1, Relaxed)));
    {
        let mut out = fs::File::create(&tmp)?;
        out.write_all(body)?;
    }
    fs::rename(&tmp, &path)?;
    progress.chunks_new.fetch_add(1, Relaxed);
    progress.bytes_new.fetch_add(body.len() as u64, Relaxed);
    Ok(ChunkRef(hash, data.len() as u32, body.len() as u32))
}

/// Read a chunk back from a store (used by verification tools / tests).
pub fn load_chunk(store: &Path, c: &ChunkRef) -> Result<Vec<u8>> {
    let raw = fs::read(store.join(chunk_path(c.hash())))?;
    let data = if c.compressed() { zstd::bulk::decompress(&raw, c.size() as usize)? } else { raw };
    anyhow::ensure!(Hash32::of(&data) == *c.hash(), "chunk hash mismatch");
    Ok(data)
}

/// New file list = base files, minus deletes, with overlay files replacing/adding.
pub fn apply_overlay(base: &[FileEntry], overlay: Vec<FileEntry>, deletes: &[String]) -> Vec<FileEntry> {
    let mut map: BTreeMap<String, FileEntry> = base.iter().map(|f| (f.path.to_lowercase(), f.clone())).collect();
    for d in deletes {
        let d = d.to_lowercase();
        let prefix = format!("{}/", d.trim_end_matches('/'));
        map.retain(|k, _| *k != d && !k.starts_with(&prefix));
    }
    for f in overlay {
        // Windows is case-insensitive: an overlay file replaces a base file differing only in case.
        map.insert(f.path.to_lowercase(), f);
    }
    map.into_values().collect()
}

struct HashingReader<'a, R> {
    inner: R,
    hasher: &'a mut blake3::Hasher,
}

impl<R: Read> Read for HashingReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rnd(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn pack_dedupes_patched_file() {
        let tmp = std::env::temp_dir().join(format!("iraqi-core-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let (a, b, store) = (tmp.join("a"), tmp.join("b"), tmp.join("store"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let data = rnd(1, 12 << 20);
        fs::write(a.join("big.bin"), &data).unwrap();
        let mut patched = data.clone();
        patched.splice(5_000_000..5_000_000, rnd(2, 3000)); // insertion in the middle
        fs::write(b.join("big.bin"), &patched).unwrap();

        let p1 = PackProgress::default();
        let e1 = pack_dir(&a, &store, &p1, &AtomicBool::new(false)).unwrap();
        let p2 = PackProgress::default();
        let e2 = pack_dir(&b, &store, &p2, &AtomicBool::new(false)).unwrap();
        assert_eq!(e1[0].size, data.len() as u64);
        // only a couple of chunks around the insertion should be new
        let new = p2.chunks_new.load(Relaxed);
        assert!(new <= 3, "expected <=3 new chunks, got {new}");
        // round-trip
        let mut out = Vec::new();
        for c in &e2[0].chunks {
            out.extend(load_chunk(&store, c).unwrap());
        }
        assert_eq!(out, patched);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn overlay() {
        let f = |p: &str| FileEntry { path: p.into(), size: 0, hash: Hash32::default(), chunks: vec![] };
        let out = apply_overlay(&[f("a.txt"), f("dir/x"), f("dir/y"), f("keep")], vec![f("A.txt"), f("new")], &["dir".into()]);
        let names: Vec<_> = out.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, vec!["A.txt", "keep", "new"]);
    }
}
