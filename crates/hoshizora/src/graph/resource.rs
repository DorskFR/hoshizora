//! Source files of an indexed tree.

use std::io::Read;
use std::path::{Component, Path};

use hoshizora_model::api::Source;

use crate::error::{AppError, bad_request, not_found};

pub const SOURCE_UNAVAILABLE: &str =
    "source not available: the project's checkout is missing (purged clone); reindex to restore it";

/// Larger files are refused rather than read: the whole file is buffered to slice lines.
pub const MAX_SOURCE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads lines `start..=end` (1-based) of `file`, which must stay inside `root` and outside `.git`.
/// Blocking: call from `spawn_blocking`.
pub fn read_source(root: &Path, file: &str, start: u32, end: u32) -> Result<Source, AppError> {
    let rel = Path::new(file);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(bad_request(
            "file must be a relative path inside the indexed root",
        ));
    }
    let root_canon = root.canonicalize().map_err(|_| not_found("root"))?;
    let full = root_canon
        .join(rel)
        .canonicalize()
        .map_err(|_| not_found("file"))?;
    if !full.starts_with(&root_canon) {
        return Err(bad_request("file escapes the indexed root"));
    }
    if full
        .strip_prefix(&root_canon)
        .ok()
        .and_then(|r| r.components().next())
        .is_some_and(|c| c.as_os_str() == ".git")
    {
        return Err(bad_request("file must not be inside .git"));
    }
    let too_large = || {
        AppError::payload_too_large(format!(
            "file exceeds the {MAX_SOURCE_BYTES}-byte source limit"
        ))
    };
    let handle = std::fs::File::open(&full).map_err(|_| not_found("file"))?;
    let meta = handle.metadata().map_err(|_| not_found("file"))?;
    if !meta.is_file() {
        return Err(not_found("file"));
    }
    if meta.len() > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    let mut text = String::new();
    handle
        .take(MAX_SOURCE_BYTES + 1)
        .read_to_string(&mut text)
        .map_err(|_| not_found("file"))?;
    if text.len() as u64 > MAX_SOURCE_BYTES {
        return Err(too_large());
    }
    let lines: Vec<&str> = text.lines().collect();
    let total = u32::try_from(lines.len()).unwrap_or(u32::MAX);
    let end = end.min(total);
    let selected = if start > end {
        String::new()
    } else {
        lines[(start - 1) as usize..end as usize].join("\n")
    };
    Ok(Source {
        file: file.to_string(),
        start_line: start,
        end_line: end,
        text: selected,
    })
}
