//! Download / update / verify engine.
//!
//! Install and update are the same operation: given the installed manifest (if any) and
//! the target manifest, every file that changed is rebuilt in `.iraqi/staging/` from
//!   * chunks already present in the installed files (read locally, hash-checked), or
//!   * chunks fetched from the CDN (hash-checked).
//! Each unique chunk is fetched once and written to every place it appears. Completed
//! chunk hashes are appended to `.iraqi/done.log`, so a pause, crash or reboot resumes
//! exactly where it stopped. When everything is staged, files are moved into place
//! (`.iraqi/finalizing` makes that step restartable) and the new manifest is committed.

use anyhow::{bail, Context, Result};
use iraqi_core::{chunk_url_path, paths::join_safe, ChunkRef, FileEntry, Hash32, Manifest};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const META: &str = ".iraqi";

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

/// The server refused the download token (signed out, account disabled, game taken away).
#[derive(Debug)]
pub struct Denied;
impl std::fmt::Display for Denied {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The server refused the download — sign in again or ask for access to this game")
    }
}
impl std::error::Error for Denied {}

pub fn is_denied(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Denied>().is_some()
}

#[derive(Default)]
pub struct Progress {
    pub phase: Mutex<&'static str>,
    pub dl_total: AtomicU64,
    pub dl_done: AtomicU64,
    pub disk_total: AtomicU64,
    pub disk_done: AtomicU64,
}

impl Progress {
    fn phase(&self, p: &'static str) {
        *self.phase.lock().unwrap() = p;
    }
}

/// Global token-bucket bandwidth limiter (0 = unlimited).
pub struct Limiter {
    pub rate: AtomicU64,
    state: tokio::sync::Mutex<(f64, Instant)>,
}

impl Limiter {
    pub fn new(rate: u64) -> Self {
        Limiter { rate: AtomicU64::new(rate), state: tokio::sync::Mutex::new((0.0, Instant::now())) }
    }
    pub async fn consume(&self, n: usize) {
        let rate = self.rate.load(Relaxed) as f64;
        if rate <= 0.0 {
            return;
        }
        let mut s = self.state.lock().await;
        let now = Instant::now();
        s.0 = (s.0 + now.duration_since(s.1).as_secs_f64() * rate).min(rate);
        s.1 = now;
        s.0 -= n as f64;
        if s.0 < 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(-s.0 / rate)).await;
        }
    }
}

pub struct Ctx {
    pub http: reqwest::Client,
    pub cdn: String,
    /// Download token from the catalog; refreshed in place while a long download runs.
    pub token: Arc<std::sync::RwLock<String>>,
    pub connections: usize,
    pub limiter: Arc<Limiter>,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Progress>,
}

impl Ctx {
    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let token = self.token.read().unwrap().clone();
        Self::checked(self.http.get(url).bearer_auth(token).send().await?)
    }
    /// A chunk request carries the token as `X-Token`: Cloudflare never caches a request with
    /// `Authorization`, and a cached chunk comes from its edge in the player's country.
    async fn get_chunk(&self, url: &str) -> Result<reqwest::Response> {
        let token = self.token.read().unwrap().clone();
        Self::checked(self.http.get(url).header("x-token", token).send().await?)
    }
    fn checked(resp: reqwest::Response) -> Result<reqwest::Response> {
        if matches!(resp.status().as_u16(), 401 | 403) {
            return Err(Denied.into());
        }
        Ok(resp.error_for_status()?)
    }
    fn check(&self) -> Result<()> {
        if self.cancel.load(Relaxed) {
            return Err(Cancelled.into());
        }
        Ok(())
    }
}

pub fn is_cancelled(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Cancelled>().is_some()
}

// ---------------------------------------------------------------- local state

pub fn read_installed(dir: &Path) -> Option<Manifest> {
    fs::read(dir.join(META).join("manifest.json.zst")).ok().and_then(|b| Manifest::decode(&b).ok())
}

fn read_done_log(p: &Path) -> HashSet<Hash32> {
    let mut set = HashSet::new();
    if let Ok(b) = fs::read(p) {
        for c in b.chunks_exact(32) {
            set.insert(Hash32(c.try_into().unwrap()));
        }
    }
    set
}

pub fn has_partial(dir: &Path) -> bool {
    dir.join(META).join("pending.json.zst").exists()
}

/// Remove an unfinished download (staging + resume state). Installed files are untouched.
pub fn discard_partial(dir: &Path) {
    let m = dir.join(META);
    let _ = fs::remove_dir_all(m.join("staging"));
    for f in ["pending.json.zst", "done.log", "finalizing"] {
        let _ = fs::remove_file(m.join(f));
    }
    if read_installed(dir).is_none() {
        let _ = fs::remove_dir(&m);
        let _ = fs::remove_dir(dir);
    }
}

// ---------------------------------------------------------------- positioned IO

#[cfg(windows)]
fn write_at(f: &File, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, off)?;
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}
#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], off: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, off)
}
#[cfg(windows)]
fn read_at(f: &File, mut buf: &mut [u8], mut off: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_read(buf, off)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        off += n as u64;
    }
    Ok(())
}
#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
}

/// Small cache of open write handles so a big file is not reopened per chunk.
struct Handles(Mutex<HashMap<usize, Arc<File>>>);
impl Handles {
    fn get(&self, idx: usize, path: &Path) -> std::io::Result<Arc<File>> {
        let mut m = self.0.lock().unwrap();
        if let Some(f) = m.get(&idx) {
            return Ok(f.clone());
        }
        if m.len() > 128 {
            m.clear();
        }
        let f = Arc::new(OpenOptions::new().write(true).open(path)?);
        m.insert(idx, f.clone());
        Ok(f)
    }
}

// ---------------------------------------------------------------- work execution

struct Work {
    chunk: ChunkRef,
    /// (target file index, offset)
    targets: Vec<(usize, u64)>,
    local: Option<(PathBuf, u64)>,
}

/// Download work (unpacking, hash checks, disk writes) runs at background priority: Windows gives
/// the CPU, the disk and memory to the player's other programs first, so a fast download can never
/// make the PC freeze. Set once per thread.
fn background() {
    #[cfg(test)]
    if std::env::var_os("STRESS_NO_BG").is_some() {
        return;
    }
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    DONE.with(|d| {
        if !d.replace(true) {
            #[cfg(windows)]
            unsafe {
                use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
                SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
        }
    });
}

/// Order work so `pop()` takes local copies first, then downloads, each front to back through the
/// files: writing in file order keeps Windows from zero-filling huge gaps in the pre-sized files
/// (on a hard drive that stalls the whole PC).
fn in_file_order(work: &mut [Work]) {
    #[cfg(test)]
    if std::env::var_os("STRESS_OLD_ORDER").is_some() {
        return; // the order before 0.3.7 (hash order), to compare
    }
    work.sort_by_key(|w| std::cmp::Reverse((w.local.is_none(), w.targets.first().copied().unwrap_or((usize::MAX, 0)))));
}

/// A chunk request that sends nothing for this long is dropped and asked again on a fresh
/// connection: a stuck connection on a lossy line otherwise holds a download slot for a minute.
const STALL: Duration = Duration::from_secs(8);

#[derive(Debug)]
struct Stalled;
impl std::fmt::Display for Stalled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("connection stalled")
    }
}
impl std::error::Error for Stalled {}

async fn fetch_chunk(ctx: &Ctx, c: &ChunkRef) -> Result<Vec<u8>> {
    let url = format!("{}{}", ctx.cdn, chunk_url_path(c.hash()));
    let (mut failures, mut stalls) = (0u32, 0u32);
    loop {
        ctx.check()?;
        // bytes of this try already shown in the progress; taken back if the try fails
        let got = std::sync::atomic::AtomicU64::new(0);
        let res: Result<Vec<u8>> = async {
            let mut resp = tokio::time::timeout(STALL * 2, ctx.get_chunk(&url)).await.map_err(|_| Stalled)??;
            let mut raw = Vec::with_capacity(c.stored() as usize);
            while let Some(part) = tokio::time::timeout(STALL, resp.chunk()).await.map_err(|_| Stalled)?? {
                ctx.check()?;
                ctx.limiter.consume(part.len()).await;
                ctx.progress.dl_done.fetch_add(part.len() as u64, Relaxed);
                got.fetch_add(part.len() as u64, Relaxed);
                raw.extend_from_slice(&part);
            }
            if raw.len() != c.stored() as usize {
                bail!("size mismatch for chunk {:?}", c.hash());
            }
            let c2 = *c;
            tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
                background();
                let data = if c2.compressed() { zstd::bulk::decompress(&raw, c2.size() as usize)? } else { raw };
                anyhow::ensure!(Hash32::of(&data) == *c2.hash(), "corrupt chunk {:?}", c2.hash());
                Ok(data)
            })
            .await?
        }
        .await;
        let e = match res {
            Ok(d) => return Ok(d),
            Err(e) => e,
        };
        ctx.progress.dl_done.fetch_sub(got.load(Relaxed), Relaxed);
        if is_cancelled(&e) || is_denied(&e) {
            return Err(e);
        }
        // a stalled connection is dropped and the chunk asked again at once, on a fresh connection;
        // other errors back off and give up after 6 tries
        let wait = if e.downcast_ref::<Stalled>().is_some() {
            stalls += 1;
            if stalls > 30 {
                return Err(e.context("download keeps stalling — check your connection"));
            }
            100
        } else {
            failures += 1;
            if failures >= 6 {
                return Err(e.context("download failed after 6 attempts — check your connection"));
            }
            (400u64 << failures).min(8000)
        };
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
}

fn read_local(path: &Path, off: u64, c: &ChunkRef) -> Option<Vec<u8>> {
    let f = File::open(path).ok()?;
    let mut buf = vec![0u8; c.size() as usize];
    read_at(&f, &mut buf, off).ok()?;
    (Hash32::of(&buf) == *c.hash()).then_some(buf)
}

/// Run all work items with `ctx.connections` workers. `targets[i]` is the path of target file i.
async fn execute(ctx: Arc<Ctx>, work: Vec<Work>, targets: Arc<Vec<PathBuf>>, done_log: Option<PathBuf>) -> Result<()> {
    let queue = Arc::new(Mutex::new(work));
    let handles = Arc::new(Handles(Mutex::new(HashMap::new())));
    let log = match &done_log {
        Some(p) => Some(Arc::new(Mutex::new(OpenOptions::new().create(true).append(true).open(p)?))),
        None => None,
    };
    let abort = Arc::new(AtomicBool::new(false));
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..ctx.connections.max(1) {
        let (ctx, queue, handles, targets, log, abort) = (ctx.clone(), queue.clone(), handles.clone(), targets.clone(), log.clone(), abort.clone());
        set.spawn(async move {
            loop {
                if abort.load(Relaxed) {
                    return Ok(());
                }
                let Some(w) = queue.lock().unwrap().pop() else { return Ok(()) };
                ctx.check()?;
                let local = match w.local.clone() {
                    Some((p, off)) => {
                        let c = w.chunk;
                        tokio::task::spawn_blocking(move || {
                            background();
                            read_local(&p, off, &c)
                        })
                        .await?
                    }
                    None => None,
                };
                let data = match local {
                    Some(d) => d,
                    None => {
                        if w.local.is_some() {
                            // planned as local but the old file was damaged: now it's a download
                            ctx.progress.dl_total.fetch_add(w.chunk.stored() as u64, Relaxed);
                        }
                        fetch_chunk(&ctx, &w.chunk).await?
                    }
                };
                let (handles2, targets2, log2, ctx2) = (handles.clone(), targets.clone(), log.clone(), ctx.clone());
                tokio::task::spawn_blocking(move || -> Result<()> {
                    background();
                    for (fi, off) in &w.targets {
                        let f = handles2.get(*fi, &targets2[*fi]).with_context(|| format!("opening {}", targets2[*fi].display()))?;
                        write_at(&f, &data, *off).with_context(|| format!("writing {}", targets2[*fi].display()))?;
                        ctx2.progress.disk_done.fetch_add(data.len() as u64, Relaxed);
                    }
                    if let Some(l) = log2 {
                        l.lock().unwrap().write_all(&w.chunk.hash().0)?;
                    }
                    Ok(())
                })
                .await??;
            }
        });
    }
    let mut first_err: Option<anyhow::Error> = None;
    while let Some(r) = set.join_next().await {
        let r: Result<()> = r.map_err(|e| anyhow::anyhow!(e)).and_then(|x| x);
        if let Err(e) = r {
            abort.store(true, Relaxed);
            // prefer a real error over the cancellation it triggered
            if first_err.as_ref().map_or(true, |f| is_cancelled(f) && !is_cancelled(&e)) {
                first_err = Some(e);
            }
        }
    }
    if let Some(l) = &log {
        let _ = l.lock().unwrap().flush();
    }
    match first_err {
        Some(e) => Err(e),
        None => ctx.check(),
    }
}

// ---------------------------------------------------------------- install / update

pub struct InstallResult {
    pub manifest: Manifest,
}

async fn fetch_manifest(ctx: &Ctx, rel: &str) -> Result<Vec<u8>> {
    let url = if rel.starts_with("https://") || rel.starts_with("http://") { rel.to_string() } else { format!("{}{}", ctx.cdn, rel) };
    let mut last = anyhow::anyhow!("no attempt");
    for attempt in 0..4u32 {
        ctx.check()?;
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(500 << attempt)).await;
        }
        match async { Ok::<_, anyhow::Error>(ctx.get(&url).await?.bytes().await?.to_vec()) }.await {
            Ok(b) => return Ok(b),
            Err(e) if is_denied(&e) => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last.context("could not download the game manifest"))
}

/// Install or update the game in `dir` to the build whose manifest is at `manifest_rel`
/// (absolute URL, or a path under the CDN).
pub async fn install(ctx: Arc<Ctx>, dir: PathBuf, build_id: &str, manifest_rel: &str) -> Result<InstallResult> {
    let meta = dir.join(META);
    fs::create_dir_all(&meta).with_context(|| format!("cannot create {}", dir.display()))?;
    let pending_path = meta.join("pending.json.zst");
    let done_path = meta.join("done.log");
    let fin_marker = meta.join("finalizing");
    let staging = meta.join("staging");
    ctx.progress.phase("preparing");

    // 1. target manifest (reuse the pending one when resuming the same build)
    let pending = fs::read(&pending_path).ok().and_then(|b| Manifest::decode(&b).ok().map(|m| (m, b)));
    let (target, target_bytes) = match pending {
        Some((m, b)) if m.build == build_id => (m, b),
        _ => {
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_file(&done_path);
            let _ = fs::remove_file(&fin_marker);
            let b = fetch_manifest(&ctx, manifest_rel).await?;
            let m = Manifest::decode(&b)?;
            anyhow::ensure!(m.build == build_id, "manifest does not match the build");
            fs::write(&pending_path, &b)?;
            (m, b)
        }
    };
    let old = read_installed(&dir);

    if !fin_marker.exists() {
        // 2. plan
        let old_by_path: HashMap<String, &FileEntry> =
            old.iter().flat_map(|m| m.files.iter()).map(|f| (f.path.to_lowercase(), f)).collect();
        let mut local_src: HashMap<Hash32, (PathBuf, u64)> = HashMap::new();
        if let Some(o) = &old {
            for f in &o.files {
                let p = join_safe(&dir, &f.path)?;
                if fs::metadata(&p).map(|m| m.len() == f.size).unwrap_or(false) {
                    for (off, c) in f.offsets() {
                        local_src.entry(*c.hash()).or_insert_with(|| (p.clone(), off));
                    }
                }
            }
        }
        let done = read_done_log(&done_path);
        let mut targets: Vec<PathBuf> = Vec::new();
        let mut sizes: Vec<u64> = Vec::new();
        let mut work: HashMap<Hash32, Work> = HashMap::new();
        for f in &target.files {
            let unchanged = old_by_path.get(&f.path.to_lowercase()).is_some_and(|o| o.hash == f.hash && o.path == f.path)
                && fs::metadata(join_safe(&dir, &f.path)?).map(|m| m.len() == f.size).unwrap_or(false);
            if unchanged {
                continue;
            }
            let ti = targets.len();
            targets.push(join_safe(&staging, &f.path)?);
            sizes.push(f.size);
            for (off, c) in f.offsets() {
                if done.contains(c.hash()) {
                    continue;
                }
                work.entry(*c.hash())
                    .or_insert_with(|| Work { chunk: *c, targets: vec![], local: local_src.get(c.hash()).cloned() })
                    .targets
                    .push((ti, off));
            }
        }
        // 3. disk space + preallocate staging files
        let needed: u64 = targets
            .iter()
            .zip(&sizes)
            .map(|(t, size)| size.saturating_sub(fs::metadata(t).map(|m| m.len()).unwrap_or(0)))
            .sum();
        let free = free_space(&dir);
        if free > 0 && needed + (256 << 20) > free {
            bail!("not enough disk space: need {} more, {} free", human(needed), human(free));
        }
        for (t, &size) in targets.iter().zip(&sizes) {
            fs::create_dir_all(t.parent().unwrap())?;
            let f = OpenOptions::new().create(true).write(true).truncate(false).open(t)?;
            if f.metadata()?.len() != size {
                f.set_len(size).with_context(|| format!("allocating {}", t.display()))?;
            }
        }
        let dl_total: u64 = work.values().filter(|w| w.local.is_none()).map(|w| w.chunk.stored() as u64).sum();
        let disk_total: u64 = work.values().map(|w| w.chunk.size() as u64 * w.targets.len() as u64).sum();
        ctx.progress.dl_total.store(dl_total, Relaxed);
        ctx.progress.disk_total.store(disk_total, Relaxed);

        // 4. download / copy: local copies first (fast), then downloads, in file order
        let mut work: Vec<Work> = work.into_values().collect();
        in_file_order(&mut work);
        ctx.progress.phase("downloading");
        execute(ctx.clone(), work, Arc::new(targets), Some(done_path.clone())).await?;
        fs::write(&fin_marker, b"1")?;
    }

    // 5. finalize (idempotent)
    ctx.progress.phase("finalizing");
    for f in &target.files {
        let st = join_safe(&staging, &f.path)?;
        let fin = join_safe(&dir, &f.path)?;
        if st.exists() {
            fs::create_dir_all(fin.parent().unwrap())?;
            rename_replace(&st, &fin).with_context(|| format!("replacing {} — is the game running?", f.path))?;
        } else if !fs::metadata(&fin).map(|m| m.len() == f.size).unwrap_or(false) {
            bail!("{} is missing after the update — run Verify files", f.path);
        }
    }
    if let Some(o) = &old {
        let keep: HashSet<String> = target.files.iter().map(|f| f.path.to_lowercase()).collect();
        for f in &o.files {
            if !keep.contains(&f.path.to_lowercase()) {
                if let Ok(p) = join_safe(&dir, &f.path) {
                    let _ = fs::remove_file(&p);
                    remove_empty_parents(&dir, &p);
                }
            }
        }
    }
    let tmp = meta.join("manifest.json.zst.tmp");
    fs::write(&tmp, &target_bytes)?;
    rename_replace(&tmp, &meta.join("manifest.json.zst"))?;
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_file(&done_path);
    let _ = fs::remove_file(&pending_path);
    let _ = fs::remove_file(&fin_marker);
    Ok(InstallResult { manifest: target })
}

fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) => {
            // read-only targets block MoveFileEx on Windows
            if let Ok(m) = fs::metadata(to) {
                let mut p = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = fs::set_permissions(to, p);
                return fs::rename(from, to);
            }
            Err(e)
        }
    }
}

fn remove_empty_parents(root: &Path, file: &Path) {
    let mut d = file.parent();
    while let Some(p) = d {
        if p == root || !p.starts_with(root) || fs::remove_dir(p).is_err() {
            break;
        }
        d = p.parent();
    }
}

// ---------------------------------------------------------------- verify / repair

/// Re-hash every installed file and re-download anything damaged or missing. Returns repaired chunk count.
pub async fn verify(ctx: Arc<Ctx>, dir: PathBuf) -> Result<usize> {
    let m = read_installed(&dir).context("game is not installed")?;
    ctx.progress.phase("verifying");
    ctx.progress.disk_total.store(m.total, Relaxed);
    let m = Arc::new(m);
    let next = Arc::new(AtomicU64::new(0));
    let bad = Arc::new(Mutex::new(Vec::<(usize, u64, ChunkRef)>::new()));
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 4);
    let mut set = tokio::task::JoinSet::new();
    for _ in 0..threads {
        let (ctx, m, next, bad, dir) = (ctx.clone(), m.clone(), next.clone(), bad.clone(), dir.clone());
        set.spawn_blocking(move || -> Result<()> {
            background();
            let mut buf = vec![0u8; iraqi_core::CHUNK_MAX as usize];
            loop {
                let i = next.fetch_add(1, Relaxed) as usize;
                let Some(f) = m.files.get(i) else { return Ok(()) };
                let p = join_safe(&dir, &f.path)?;
                let ok_len = fs::metadata(&p).map(|x| x.len() == f.size).unwrap_or(false);
                if !ok_len {
                    if let Some(parent) = p.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    let file = OpenOptions::new().create(true).write(true).truncate(false).open(&p)?;
                    file.set_len(f.size)?;
                    let mut b = bad.lock().unwrap();
                    for (off, c) in f.offsets() {
                        b.push((i, off, *c));
                    }
                    ctx.progress.disk_done.fetch_add(f.size, Relaxed);
                    continue;
                }
                let mut file = std::io::BufReader::with_capacity(1 << 20, File::open(&p)?);
                for (off, c) in f.offsets() {
                    if ctx.cancel.load(Relaxed) {
                        return Err(Cancelled.into());
                    }
                    let b = &mut buf[..c.size() as usize];
                    file.read_exact(b)?;
                    if Hash32::of(b) != *c.hash() {
                        bad.lock().unwrap().push((i, off, *c));
                    }
                    ctx.progress.disk_done.fetch_add(c.size() as u64, Relaxed);
                }
            }
        });
    }
    while let Some(r) = set.join_next().await {
        r??;
    }
    let bad = std::mem::take(&mut *bad.lock().unwrap());
    if bad.is_empty() {
        return Ok(0);
    }
    let n = bad.len();
    let targets: Vec<PathBuf> = m.files.iter().map(|f| join_safe(&dir, &f.path)).collect::<Result<_>>()?;
    let mut work: HashMap<Hash32, Work> = HashMap::new();
    for (fi, off, c) in bad {
        work.entry(*c.hash()).or_insert_with(|| Work { chunk: c, targets: vec![], local: None }).targets.push((fi, off));
    }
    ctx.progress.phase("repairing");
    ctx.progress.dl_done.store(0, Relaxed);
    ctx.progress.disk_done.store(0, Relaxed);
    ctx.progress.dl_total.store(work.values().map(|w| w.chunk.stored() as u64).sum(), Relaxed);
    ctx.progress.disk_total.store(work.values().map(|w| w.chunk.size() as u64 * w.targets.len() as u64).sum(), Relaxed);
    let mut work: Vec<Work> = work.into_values().collect();
    in_file_order(&mut work);
    execute(ctx, work, Arc::new(targets), None).await?;
    Ok(n)
}

// ---------------------------------------------------------------- uninstall

/// Delete exactly the files the launcher installed (never the whole folder blindly).
pub fn uninstall(dir: &Path) -> Result<()> {
    if let Some(m) = read_installed(dir) {
        for f in &m.files {
            if let Ok(p) = join_safe(dir, &f.path) {
                let _ = fs::remove_file(&p);
                remove_empty_parents(dir, &p);
            }
        }
    }
    let _ = fs::remove_dir_all(dir.join(META));
    let _ = fs::remove_dir(dir);
    Ok(())
}

// ---------------------------------------------------------------- disk

pub fn human(b: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", u[i])
}

/// Free bytes on the volume holding `p` (0 if unknown).
pub fn free_space(p: &Path) -> u64 {
    let mut cur = Some(p);
    while let Some(c) = cur {
        if c.exists() {
            return free_space_existing(c);
        }
        cur = c.parent();
    }
    0
}

#[cfg(windows)]
fn free_space_existing(p: &Path) -> u64 {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    if ok != 0 {
        free
    } else {
        0
    }
}
#[cfg(not(windows))]
fn free_space_existing(_p: &Path) -> u64 {
    0
}

#[derive(Serialize)]
pub struct Drive {
    pub root: String,
    pub free: u64,
}

/// Fixed drives with free space, largest first (Windows).
pub fn drives() -> Vec<Drive> {
    let mut v = Vec::new();
    #[cfg(windows)]
    for l in b'C'..=b'Z' {
        let root = format!("{}:\\", l as char);
        if Path::new(&root).exists() {
            let free = free_space_existing(Path::new(&root));
            if free > 0 {
                v.push(Drive { root, free });
            }
        }
    }
    v.sort_by(|a, b| b.free.cmp(&a.free));
    v
}

#[cfg(test)]
mod limiter_tests {
    use super::*;

    #[tokio::test]
    async fn limits_the_rate_and_can_be_lifted() {
        let l = Limiter::new(1 << 20); // 1 MB/s
        let t = Instant::now();
        for _ in 0..48 {
            l.consume(64 << 10).await; // 3 MB in 64 KB reads
        }
        let s = t.elapsed().as_secs_f64();
        assert!((1.7..3.6).contains(&s), "3 MB at 1 MB/s took {s:.2}s");
        l.rate.store(0, Relaxed); // unlimited
        let t = Instant::now();
        for _ in 0..48 {
            l.consume(64 << 10).await;
        }
        assert!(t.elapsed() < Duration::from_millis(50));
    }
}

/// Manual stress test (not run by default): a full-speed install from a local test server, to watch
/// what a fast download does to the PC. STRESS_API, STRESS_TOKEN, STRESS_DEVICE, STRESS_BUILD,
/// STRESS_DIR, STRESS_CONN, STRESS_LIMIT (bytes/s, 0 = unlimited).
#[cfg(test)]
mod stress {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn stress_install() {
        let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("set {k}"));
        let http = reqwest::Client::builder()
            .default_headers(reqwest::header::HeaderMap::from_iter([(
                reqwest::header::HeaderName::from_static("x-device"),
                reqwest::header::HeaderValue::from_str(&env("STRESS_DEVICE")).unwrap(),
            )]))
            .http1_only()
            .build()
            .unwrap();
        let api = env("STRESS_API");
        let ctx = Arc::new(Ctx {
            http,
            cdn: format!("{api}/cdn/"),
            token: Arc::new(std::sync::RwLock::new(env("STRESS_TOKEN"))),
            connections: env("STRESS_CONN").parse().unwrap(),
            limiter: Arc::new(Limiter::new(env("STRESS_LIMIT").parse().unwrap())),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Progress::default()),
        });
        let build = env("STRESS_BUILD");
        let t = Instant::now();
        install(ctx.clone(), PathBuf::from(env("STRESS_DIR")), &build, &format!("{api}/api/v1/manifests/{build}")).await.unwrap();
        let s = t.elapsed().as_secs_f64();
        let mb = ctx.progress.dl_done.load(Relaxed) as f64 / 1048576.0;
        eprintln!("STRESS done: {mb:.0} MB in {s:.1}s = {:.0} MB/s", mb / s);
        uninstall(&PathBuf::from(env("STRESS_DIR"))).unwrap(); // the test's own files
    }
}
