//! The files of the data dir: `projects.json`, clones under `repos/`, graphs under `graphs/` and
//! saved runtime stats under `stats/`.

use std::path::{Path, PathBuf};

use anyhow::Context;
use hoshizora_model::api::{AddProject, Project};
use hoshizora_runtime::atomic::write_atomic;

use super::data::{ProjectSpec, SpecEntry};

pub fn registry_path(data_dir: &Path) -> PathBuf {
    data_dir.join("projects.json")
}

pub fn repo_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("repos").join(id)
}

pub fn graph_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("graphs").join(format!("{id}.json"))
}

/// There while a rebuild runs that a start had to begin again.
pub fn cut_off_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("graphs").join(format!("{id}.cut-off"))
}

/// `<data_dir>/stats/<project>.json`.
pub fn stats_path(data_dir: &Path, project: &str) -> PathBuf {
    data_dir.join("stats").join(format!("{project}.json"))
}

pub fn write_registry(data_dir: &Path, projects: &[Project]) -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    write_atomic(
        &registry_path(data_dir),
        &serde_json::to_vec_pretty(projects)?,
    )?;
    Ok(())
}

/// The saved projects; an unparsable file is moved aside and counts as none.
pub fn read_registry(data_dir: &Path, now_unix_secs: u64) -> anyhow::Result<Vec<Project>> {
    let path = registry_path(data_dir);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&path).with_context(|| path.display().to_string())?;
    match serde_json::from_slice(&bytes) {
        Ok(projects) => Ok(projects),
        Err(e) => {
            let aside = move_aside(&path, now_unix_secs)
                .with_context(|| format!("moving corrupt {} aside", path.display()))?;
            tracing::error!(
                error = %e,
                moved_to = %aside.display(),
                "projects.json is corrupt, starting with an empty registry"
            );
            Ok(Vec::new())
        }
    }
}

/// Deletes the graph, the saved stats and, with `clone`, the clone of a project.
pub fn delete_files(data_dir: &Path, id: &str, clone: bool) {
    remove_with_siblings(&graph_path(data_dir, id));
    remove_with_siblings(&stats_path(data_dir, id));
    let _ = std::fs::remove_file(cut_off_path(data_dir, id));
    if clone {
        let _ = std::fs::remove_dir_all(repo_dir(data_dir, id));
    }
}

/// JSON array of `{url, ref?, name?, services?}` (the add API body) or `{path, name?}`.
pub fn load_specs_file(path: &Path) -> anyhow::Result<Vec<ProjectSpec>> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let entries: Vec<SpecEntry> =
        serde_json::from_str(&text).with_context(|| path.display().to_string())?;
    entries
        .into_iter()
        .enumerate()
        .map(|(i, e)| match (e.url, e.path) {
            (Some(url), None) => Ok(ProjectSpec::Git(AddProject {
                url,
                r#ref: e.r#ref,
                name: e.name,
                services: e.services,
            })),
            (None, Some(path)) => Ok(ProjectSpec::Path { path, name: e.name }),
            _ => anyhow::bail!(
                "{}: entry {i} needs exactly one of `url` or `path`",
                path.display()
            ),
        })
        .collect()
}

/// Deletes `<id>.json` and what an interrupted write left next to it (`<id>.json.partial`,
/// `<id>.json.<n>.tmp`).
fn remove_with_siblings(path: &Path) {
    let _ = std::fs::remove_file(path);
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return;
    };
    let prefix = format!("{name}.");
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with(&prefix))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Renames `path` to a free `<path>.corrupt-<unix_secs>[-n]` and returns the new path.
fn move_aside(path: &Path, unix_secs: u64) -> std::io::Result<PathBuf> {
    let mut n = 1;
    loop {
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".corrupt-{unix_secs}"));
        if n > 1 {
            name.push(format!("-{n}"));
        }
        let aside = PathBuf::from(name);
        // `rename` overwrites silently, so the name is claimed with an empty file first.
        match std::fs::File::create_new(&aside) {
            Ok(_) => {
                if let Err(e) = std::fs::rename(path, &aside) {
                    let _ = std::fs::remove_file(&aside);
                    return Err(e);
                }
                return Ok(aside);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}
