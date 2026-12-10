use std::path::{Component, Path, PathBuf};

/// A manifest path must be relative, use `/`, and never escape the install directory.
pub fn is_safe_relative(p: &str) -> bool {
    if p.is_empty() || p.starts_with('/') || p.starts_with('\\') || p.contains('\\') || p.contains(':') || p.contains('\0') {
        return false;
    }
    p.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

/// Join a manifest path onto a root, refusing anything unsafe.
pub fn join_safe(root: &Path, rel: &str) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(is_safe_relative(rel), "unsafe path: {rel}");
    let mut out = root.to_path_buf();
    for seg in rel.split('/') {
        out.push(seg);
    }
    debug_assert!(out.components().all(|c| !matches!(c, Component::ParentDir)));
    Ok(out)
}

/// Convert an on-disk relative path to manifest form.
pub fn to_manifest_path(rel: &Path) -> Option<String> {
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => parts.push(s.to_str()?.to_string()),
            _ => return None,
        }
    }
    let s = parts.join("/");
    is_safe_relative(&s).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safety() {
        assert!(is_safe_relative("bin/game.exe"));
        assert!(!is_safe_relative("../x"));
        assert!(!is_safe_relative("a/../../x"));
        assert!(!is_safe_relative("C:/Windows"));
        assert!(!is_safe_relative("/etc/passwd"));
        assert!(!is_safe_relative("a//b"));
        assert!(!is_safe_relative("a\\b"));
    }
}
