//! iraqi.gg core: content-defined chunking, manifests and the chunk store layout.
//!
//! A *build* of a game is described by a [`Manifest`]: every file is split into
//! content-defined chunks (FastCDC, ~1 MiB average). Chunks are addressed by their
//! BLAKE3 hash and stored once in the chunk store (optionally zstd-compressed).
//! Because chunk boundaries follow content, a patched file shares almost all of its
//! chunks with the previous version, so clients only download what changed.

pub mod manifest;
pub mod pack;
pub mod paths;

pub use manifest::{ChunkRef, FileEntry, Hash32, Manifest};

/// Chunking parameters. Changing these breaks dedupe against older builds, so they are fixed.
pub const CHUNK_MIN: u32 = 256 * 1024;
pub const CHUNK_AVG: u32 = 1024 * 1024;
pub const CHUNK_MAX: u32 = 4 * 1024 * 1024;

/// Name of the optional file in an overlay folder listing paths (one per line) to delete.
pub const DELETE_LIST: &str = ".iraqi-delete";

/// Relative path of a chunk inside the store / CDN: `chunks/ab/abcdef…`.
pub fn chunk_path(hash: &Hash32) -> String {
    let h = hash.to_hex();
    format!("chunks/{}/{}", &h[..2], h)
}

/// CDN path the launcher downloads a chunk from. A chunk is named by its hash, so a copy never goes
/// stale: Cloudflare may keep it at the edge near the player. The `.bin` ending is what makes
/// Cloudflare keep it without any dashboard rule.
pub fn chunk_url_path(hash: &Hash32) -> String {
    let h = hash.to_hex();
    format!("c/{}/{}.bin", &h[..2], h)
}

/// Relative path of a build manifest inside the store / CDN.
pub fn manifest_path(game: &str, build: &str) -> String {
    format!("manifests/{game}/{build}.json.zst")
}
