//! Bounded reads of project manifests (`package.json`, `pyproject.toml`, `Cargo.toml`, `go.mod`).

use std::io::Read;
use std::path::Path;

/// Same cap the tree walk applies to source files.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Whether `path` is a regular file itself, not a symlink, device or FIFO.
pub fn is_regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// Reads a manifest inside an indexed checkout. Returns `None` for symlinks (they may point at
/// `/dev/zero` or outside the checkout), non-regular files, files over [`MAX_MANIFEST_BYTES`]
/// and non-UTF-8 content.
pub fn read_manifest(path: &Path) -> Option<String> {
    if !is_regular_file(path) {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    // The path can be swapped between the check and the open: re-check the handle and bound the read.
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_MANIFEST_BYTES).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hoshizora-manifest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_regular_file() {
        let dir = tempdir("regular");
        std::fs::write(dir.join("package.json"), "{}").unwrap();
        assert_eq!(
            read_manifest(&dir.join("package.json")).as_deref(),
            Some("{}")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_oversized_file() {
        let dir = tempdir("big");
        let path = dir.join("pyproject.toml");
        std::fs::write(&path, vec![b'#'; MAX_MANIFEST_BYTES as usize + 1]).unwrap();
        assert_eq!(read_manifest(&path), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_to_dev_zero() {
        let dir = tempdir("zero");
        let path = dir.join("package.json");
        std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
        assert_eq!(read_manifest(&path), None);
        assert!(!is_regular_file(&path));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
