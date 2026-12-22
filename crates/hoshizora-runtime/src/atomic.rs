//! Atomic file replacement that tolerates concurrent writers of the same path.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Replaces `path` with `bytes`: readers see the old or the new content, never a mix.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut temp = TempFile::create(path)?;
    temp.file.write_all(bytes)?;
    temp.commit(path)
}

/// A sibling of the target owned by one writer, removed on drop unless committed.
struct TempFile {
    file: File,
    path: PathBuf,
    committed: bool,
}

impl TempFile {
    fn create(target: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let mut name = OsString::from(target.file_name().unwrap_or_default());
            name.push(format!(".{}-{n}.tmp", std::process::id()));
            let path = target.with_file_name(name);
            // Every container runs as pid 1, so another writer or a crashed run may own the name.
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        path,
                        committed: false,
                    });
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn commit(mut self, target: &Path) -> std::io::Result<()> {
        self.file.sync_all()?;
        std::fs::rename(&self.path, target)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hoshizora-atomic-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn overlapping_writers_never_mix_their_bytes() {
        let dir = temp_dir("overlap");
        let path = dir.join("p.json");
        let mut a = TempFile::create(&path).unwrap();
        a.file.write_all(b"aaaa").unwrap();
        let mut b = TempFile::create(&path).unwrap();
        b.file.write_all(b"bb").unwrap();
        a.file.write_all(b"aaaa").unwrap();
        a.commit(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"aaaaaaaa");
        b.commit(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"bb");
        assert_eq!(names(&dir), ["p.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_write_leaves_no_temp_file() {
        let dir = temp_dir("failed");
        let path = dir.join("p.json");
        std::fs::create_dir(&path).unwrap();
        assert!(write_atomic(&path, b"x").is_err());
        assert_eq!(names(&dir), ["p.json"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
