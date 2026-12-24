//! What a project is declared as, and the rules on its versions and status.

use std::path::{Path, PathBuf};

use hoshizora_model::api::{AddProject, Project, ProjectSource, ProjectStatus};

use crate::git;

/// Outcome of one remote check of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refresh {
    /// Not a git project, or already cloning/indexing.
    Skipped,
    /// The tracked ref still points at the indexed commit.
    Unchanged,
    /// The ref moved (or a version tag was adopted); a rebuild is queued.
    Reindexing,
}

/// One project to register at startup: a git URL with the same fields as the add API, or a
/// local source tree.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectSpec {
    Git(AddProject),
    Path { path: PathBuf, name: Option<String> },
}

#[derive(serde::Deserialize)]
pub struct SpecEntry {
    pub url: Option<String>,
    pub path: Option<PathBuf>,
    pub r#ref: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub services: Vec<String>,
}

/// Looks like a git URL rather than a local path (`--project` accepts both).
pub fn is_url(spec: &str) -> bool {
    git::validate_url(spec, true).is_ok()
}

/// `[name=]<url>[@ref]` or `[name=]<path>`. The ref is the part after the last `@` when it
/// contains neither `/` nor `:`, so `git@host:owner/repo` and `ssh://git@host/...` stay intact;
/// refs with a slash need the projects file.
pub fn parse_spec(spec: &str) -> anyhow::Result<ProjectSpec> {
    let spec = spec.trim();
    let (name, rest) = match spec.split_once('=') {
        Some((n, rest))
            if !n.is_empty()
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ')) =>
        {
            (Some(n.trim().to_string()), rest)
        }
        _ => (None, spec),
    };
    if rest.is_empty() {
        anyhow::bail!("empty project spec");
    }
    let (url, r#ref) = match rest.rsplit_once('@') {
        Some((url, r)) if !r.is_empty() && !r.contains('/') && !r.contains(':') => {
            (url, Some(r.to_string()))
        }
        _ => (rest, None),
    };
    if is_url(url) {
        if let Some(r) = &r#ref {
            git::validate_ref(r)?;
        }
        return Ok(ProjectSpec::Git(AddProject {
            url: url.to_string(),
            r#ref,
            name,
            services: Vec::new(),
        }));
    }
    if is_url(rest) {
        return Ok(ProjectSpec::Git(AddProject {
            url: rest.to_string(),
            r#ref: None,
            name,
            services: Vec::new(),
        }));
    }
    Ok(ProjectSpec::Path {
        path: PathBuf::from(rest),
        name,
    })
}

pub fn path_slug(path: &Path) -> String {
    git::slugify(
        &path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

pub fn transient_failure(project: &Project) -> bool {
    project.status == ProjectStatus::Failed
        && matches!(project.source, ProjectSource::Git { .. })
        && project.error.as_deref().is_some_and(git::is_transient)
}

/// The ref a git project is built from.
pub fn followed_ref(project: &Project) -> Option<&str> {
    match &project.source {
        ProjectSource::Git { r#ref, .. } => Some(
            project
                .tracked_ref
                .as_deref()
                .or(r#ref.as_deref())
                .unwrap_or("HEAD"),
        ),
        ProjectSource::Path { .. } => None,
    }
}

/// Whether the project follows deployed versions but not yet the one seen last.
pub fn version_unfollowed(project: &Project) -> bool {
    matches!(project.source, ProjectSource::Git { r#ref: None, .. })
        && project.seen_version.as_deref().is_some_and(|version| {
            !version_tags(version)
                .iter()
                .any(|tag| project.tracked_ref.as_deref() == Some(tag))
        })
}

pub fn busy(status: ProjectStatus) -> bool {
    matches!(status, ProjectStatus::Cloning | ProjectStatus::Indexing)
}

pub fn initial_status(source: &ProjectSource) -> ProjectStatus {
    match source {
        ProjectSource::Git { .. } => ProjectStatus::Cloning,
        ProjectSource::Path { .. } => ProjectStatus::Indexing,
    }
}

/// Orders versions by semver precedence (a pre-release sorts below its release); versions that
/// do not parse sort below the ones that do, then by text.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    match (parse_version(a), parse_version(b)) {
        (Some(x), Some(y)) => x.0.cmp(&y.0).then_with(|| compare_pre(&x.1, &y.1)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

pub fn parse_version(v: &str) -> Option<([u64; 3], Vec<&str>)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split_once('+').map_or(v, |(v, _)| v);
    let (core, pre) = v.split_once('-').map_or((v, ""), |(c, p)| (c, p));
    let mut nums = [0u64; 3];
    let mut parts = core.split('.');
    for (i, part) in parts.by_ref().enumerate() {
        if i >= 3 {
            return None;
        }
        nums[i] = part.parse().ok()?;
    }
    let pre = if pre.is_empty() {
        Vec::new()
    } else {
        pre.split('.').collect()
    };
    Some((nums, pre))
}

fn compare_pre(a: &[&str], b: &[&str]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    for (x, y) in a.iter().zip(b) {
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => x.cmp(y),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Tags a deployed `service.version` may be published under, most conventional first.
pub fn version_tags(version: &str) -> Vec<String> {
    let version = version.trim();
    let bare = version.trim_start_matches('v');
    if git::validate_ref(bare).is_err() {
        return Vec::new();
    }
    vec![format!("v{bare}"), bare.to_string()]
}
