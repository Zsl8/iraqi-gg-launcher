use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

/// 32-byte BLAKE3 hash, serialized as lowercase hex.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Hash32(pub [u8; 32]);

impl Hash32 {
    pub fn of(data: &[u8]) -> Self {
        Hash32(*blake3::hash(data).as_bytes())
    }
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
    pub fn from_hex(s: &str) -> Option<Self> {
        let mut out = [0u8; 32];
        hex::decode_to_slice(s, &mut out).ok()?;
        Some(Hash32(out))
    }
}

impl fmt::Debug for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", &self.to_hex()[..12])
    }
}

impl Serialize for Hash32 {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Hash32 {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
        Hash32::from_hex(&s).ok_or_else(|| de::Error::custom("bad hash"))
    }
}

/// One chunk of a file: `(hash, raw size, stored size)`.
/// `stored == size` means the chunk is stored raw, otherwise zstd-compressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRef(pub Hash32, pub u32, pub u32);

impl ChunkRef {
    pub fn hash(&self) -> &Hash32 {
        &self.0
    }
    pub fn size(&self) -> u32 {
        self.1
    }
    pub fn stored(&self) -> u32 {
        self.2
    }
    pub fn compressed(&self) -> bool {
        self.2 != self.1
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative path with `/` separators.
    #[serde(rename = "p")]
    pub path: String,
    #[serde(rename = "s")]
    pub size: u64,
    /// BLAKE3 of the whole file.
    #[serde(rename = "h")]
    pub hash: Hash32,
    #[serde(rename = "c")]
    pub chunks: Vec<ChunkRef>,
}

impl FileEntry {
    /// Byte offset of each chunk inside the file.
    pub fn offsets(&self) -> impl Iterator<Item = (u64, &ChunkRef)> {
        let mut off = 0u64;
        self.chunks.iter().map(move |c| {
            let o = off;
            off += c.size() as u64;
            (o, c)
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    #[serde(rename = "v")]
    pub format: u32,
    pub game: String,
    pub build: String,
    pub version: String,
    pub created: u64,
    pub total: u64,
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub const FORMAT: u32 = 1;

    pub fn new(game: &str, build: &str, version: &str, created: u64, mut files: Vec<FileEntry>) -> Self {
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let total = files.iter().map(|f| f.size).sum();
        Manifest { format: Self::FORMAT, game: game.into(), build: build.into(), version: version.into(), created, total, files }
    }

    pub fn chunk_count(&self) -> usize {
        self.files.iter().map(|f| f.chunks.len()).sum()
    }

    /// Bytes that have to be fetched from the CDN (stored size) for chunks not present in `have`.
    pub fn download_size_against(&self, have: &std::collections::HashSet<Hash32>) -> u64 {
        let mut seen = std::collections::HashSet::new();
        let mut n = 0;
        for f in &self.files {
            for c in &f.chunks {
                if !have.contains(c.hash()) && seen.insert(*c.hash()) {
                    n += c.stored() as u64;
                }
            }
        }
        n
    }

    pub fn encode(&self) -> anyhow::Result<Vec<u8>> {
        let json = serde_json::to_vec(self)?;
        Ok(zstd::encode_all(&json[..], 9)?)
    }

    pub fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let json = zstd::decode_all(bytes)?;
        let m: Manifest = serde_json::from_slice(&json)?;
        anyhow::ensure!(m.format == Self::FORMAT, "unsupported manifest format {}", m.format);
        for f in &m.files {
            anyhow::ensure!(crate::paths::is_safe_relative(&f.path), "unsafe path in manifest: {}", f.path);
        }
        Ok(m)
    }
}
