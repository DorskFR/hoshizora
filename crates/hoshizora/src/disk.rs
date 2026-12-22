//! Sizes on disk and the limits a clone must stay within.

use std::path::Path;

use hoshizora_model::api::DiskSpace;

#[derive(Debug, Clone, Copy)]
pub struct DiskLimits {
    /// Largest clone, checkout and `.git` together.
    pub max_repo_bytes: u64,
    /// Kept free on the data disk, for the registry, stats and graphs.
    pub min_free_bytes: u64,
}

/// A clone or fetch was refused or stopped because of [`DiskLimits`].
#[derive(Debug)]
pub struct LimitExceeded(String);

impl std::fmt::Display for LimitExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LimitExceeded {}

impl DiskLimits {
    /// Blocking: walks `dir`.
    pub fn check(&self, dir: &Path) -> Result<(), LimitExceeded> {
        let free = dir
            .ancestors()
            .find(|p| p.exists())
            .and_then(disk_space)
            .map_or(u64::MAX, |d| d.free_bytes);
        if free < self.min_free_bytes {
            return Err(LimitExceeded(format!(
                "only {} MB free on the data disk, {} MB must stay free (HOSHIZORA_MIN_FREE_BYTES)",
                free / 1_000_000,
                self.min_free_bytes / 1_000_000
            )));
        }
        if dir_size(dir) > self.max_repo_bytes {
            return Err(LimitExceeded(format!(
                "repository is larger than {} MB (HOSHIZORA_MAX_REPO_BYTES)",
                self.max_repo_bytes / 1_000_000
            )));
        }
        Ok(())
    }
}

/// Bytes under `path` (a file or a tree), symlinks counted as themselves and never followed.
pub fn dir_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

#[cfg(unix)]
pub fn disk_space(path: &Path) -> Option<DiskSpace> {
    let probe = if path.exists() {
        path
    } else {
        path.parent().filter(|p| p.exists())?
    };
    let st = rustix::fs::statvfs(probe).ok()?;
    Some(DiskSpace {
        total_bytes: st.f_blocks.saturating_mul(st.f_frsize),
        free_bytes: st.f_bavail.saturating_mul(st.f_frsize),
    })
}

#[cfg(not(unix))]
pub fn disk_space(_path: &Path) -> Option<DiskSpace> {
    None
}
