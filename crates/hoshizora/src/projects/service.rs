//! The project registry, the background clone + index jobs that move a project to `ready`, and
//! the periodic remote check that reindexes an opted-in git project when its tracked ref moves.

use std::collections::HashSet;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use anyhow::Context;
use hoshizora_model::Graph;
use hoshizora_model::api::{
    AddProject, Project, ProjectSource, ProjectStatus, ProjectStorage, PurgeReport, Purged,
    SeenVersion, Storage, UpdateProject,
};
use hoshizora_model::clock::Clock;
use hoshizora_runtime::RuntimeConfig;
use tokio::sync::watch;

use super::data::{
    ProjectSpec, Refresh, busy, compare_versions, followed_ref, initial_status, parse_version,
    path_slug, transient_failure, version_tags, version_unfollowed,
};
use super::resource;
use crate::disk::{LimitExceeded, dir_size, disk_space};
use crate::error::AppError;
use crate::git::{self, GitOptions};
use crate::graph::GraphQueries;
use crate::runtime::ProjectState;

/// Builds the graph of a source root, writes it to the output path and returns it.
pub type Indexer = Arc<dyn Fn(&Path, &Path) -> anyhow::Result<Graph> + Send + Sync>;

/// An [`Indexer`] that builds the graph in this process.
#[cfg(test)]
pub fn in_process(
    build: impl Fn(&Path) -> anyhow::Result<Graph> + Send + Sync + 'static,
) -> Indexer {
    Arc::new(move |root: &Path, output: &Path| {
        let graph = build(root)?;
        hoshizora_core::save(&graph, output)?;
        Ok(graph)
    })
}

/// Resolves a ref on a remote to a commit; the production implementation shells out to
/// `git ls-remote`, tests answer from a table.
pub trait Remote: Send + Sync {
    fn ls_remote<'a>(
        &'a self,
        git: &'a GitOptions,
        url: &'a str,
        r#ref: &'a str,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<String>>> + Send + 'a>>;
}

struct GitRemote;

impl Remote for GitRemote {
    fn ls_remote<'a>(
        &'a self,
        git: &'a GitOptions,
        url: &'a str,
        r#ref: &'a str,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<String>>> + Send + 'a>> {
        Box::pin(git::ls_remote(git, url, r#ref))
    }
}

pub struct ProjectEntry<Q: GraphQueries> {
    pub project: Project,
    /// Present once the graph is loaded; cleared while reindexing replaces it.
    pub state: Option<Arc<ProjectState<Q>>>,
}

pub struct AppState<Q: GraphQueries> {
    pub data_dir: PathBuf,
    pub git: GitOptions,
    config: RuntimeConfig,
    indexer: Indexer,
    remote: Arc<dyn Remote>,
    projects: RwLock<Vec<ProjectEntry<Q>>>,
    /// Held from the snapshot to the rename, so the last save always holds the newest state.
    save_slot: Mutex<()>,
    /// Clones and fetches run one at a time, apart from `index_slot` so that a slow remote does
    /// not hold up the indexing of other projects.
    clone_slot: tokio::sync::Mutex<()>,
    /// Indexing a large repository is memory heavy, so one at a time.
    index_slot: tokio::sync::Mutex<()>,
    refresh_slot: tokio::sync::Mutex<()>,
    /// Projects with a queued check for a new version that has not started yet.
    version_checks: Mutex<HashSet<String>>,
    /// Projects a check found busy, checked again when their job ends, and those whose check
    /// failed, checked again with the next periodic one.
    recheck: Mutex<HashSet<String>>,
    save_queued: AtomicBool,
    /// Projects whose spans are being dropped because they are not ready.
    dropping: Mutex<HashSet<String>>,
    clock: Arc<dyn Clock>,
    changes: watch::Sender<u64>,
}

/// Write access to the registry; dropping it wakes [`AppState::wait_until`].
struct RegistryWrite<'a, Q: GraphQueries> {
    guard: RwLockWriteGuard<'a, Vec<ProjectEntry<Q>>>,
    changes: &'a watch::Sender<u64>,
}

impl<Q: GraphQueries> Deref for RegistryWrite<'_, Q> {
    type Target = Vec<ProjectEntry<Q>>;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<Q: GraphQueries> DerefMut for RegistryWrite<'_, Q> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}

impl<Q: GraphQueries> Drop for RegistryWrite<'_, Q> {
    fn drop(&mut self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }
}

impl<Q: GraphQueries> AppState<Q> {
    pub fn new(
        data_dir: PathBuf,
        indexer: Indexer,
        config: RuntimeConfig,
        git: GitOptions,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        Self::with_remote(data_dir, indexer, config, git, Arc::new(GitRemote), clock)
    }

    pub fn with_remote(
        data_dir: PathBuf,
        indexer: Indexer,
        config: RuntimeConfig,
        git: GitOptions,
        remote: Arc<dyn Remote>,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data_dir,
            git,
            config,
            indexer,
            remote,
            projects: RwLock::new(Vec::new()),
            save_slot: Mutex::new(()),
            clone_slot: tokio::sync::Mutex::new(()),
            index_slot: tokio::sync::Mutex::new(()),
            refresh_slot: tokio::sync::Mutex::new(()),
            version_checks: Mutex::new(HashSet::new()),
            recheck: Mutex::new(HashSet::new()),
            save_queued: AtomicBool::new(false),
            dropping: Mutex::new(HashSet::new()),
            clock,
            changes: watch::Sender::new(0),
        })
    }

    /// Waits until `done` holds for the project list, rechecking after every registry write.
    #[cfg(test)]
    pub async fn wait_until(&self, done: impl Fn(&[Project]) -> bool) {
        let mut changes = self.changes.subscribe();
        while !done(&self.list()) {
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    #[cfg(test)]
    fn registry_path(&self) -> PathBuf {
        resource::registry_path(&self.data_dir)
    }

    pub fn repo_dir(&self, id: &str) -> PathBuf {
        resource::repo_dir(&self.data_dir, id)
    }

    pub fn graph_path(&self, id: &str) -> PathBuf {
        resource::graph_path(&self.data_dir, id)
    }

    fn read(&self) -> RwLockReadGuard<'_, Vec<ProjectEntry<Q>>> {
        self.projects.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> RegistryWrite<'_, Q> {
        RegistryWrite {
            guard: self.projects.write().unwrap_or_else(|e| e.into_inner()),
            changes: &self.changes,
        }
    }

    pub fn list(&self) -> Vec<Project> {
        self.read().iter().map(|e| e.project.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<Project> {
        self.read()
            .iter()
            .find(|e| e.project.id == id)
            .map(|e| e.project.clone())
    }

    /// Every registered project with its state, `None` while it is not ready.
    pub fn span_targets(&self) -> Vec<(Project, Option<Arc<ProjectState<Q>>>)> {
        self.read()
            .iter()
            .map(|e| (e.project.clone(), e.state.clone()))
            .collect()
    }

    /// Whether this is the first span dropped for `id` since it was last ready.
    pub fn first_drop(&self, id: &str) -> bool {
        self.dropping
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string())
    }

    /// `(id, services, state)` of every project that can receive spans.
    pub fn candidates(&self) -> Vec<(String, Vec<String>, Arc<ProjectState<Q>>)> {
        self.read()
            .iter()
            .filter_map(|e| {
                e.state
                    .clone()
                    .map(|s| (e.project.id.clone(), e.project.services.clone(), s))
            })
            .collect()
    }

    /// The project a request targets: `id`, or the first registered one.
    pub fn project_state(&self, id: Option<&str>) -> Result<Arc<ProjectState<Q>>, AppError> {
        let projects = self.read();
        let entry = match id {
            Some(id) => projects
                .iter()
                .find(|e| e.project.id == id)
                .ok_or_else(|| AppError::not_found("project"))?,
            None => projects
                .first()
                .ok_or_else(|| AppError::not_found("project"))?,
        };
        entry.state.clone().ok_or_else(|| {
            AppError::not_ready(
                entry.project.status,
                entry
                    .project
                    .error
                    .as_deref()
                    .unwrap_or("project is not ready"),
            )
        })
    }

    fn save(&self) -> anyhow::Result<()> {
        self.save_with(
            || self.list(),
            |projects| resource::write_registry(&self.data_dir, projects),
        )
    }

    fn save_with(
        &self,
        snapshot: impl FnOnce() -> Vec<Project>,
        write: impl FnOnce(&[Project]) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let _slot = self.save_slot.lock().unwrap_or_else(|e| e.into_inner());
        write(&snapshot())
    }

    fn persist(&self) {
        if let Err(e) = self.save() {
            tracing::error!(error = %e, "saving projects.json");
        }
    }

    /// Reads `projects.json`; projects with a graph on disk are loaded, the rest are rebuilt in
    /// the background, as is one whose last rebuild did not end or built another ref; one that did
    /// not end twice in a row is left failed on its old graph, as it may be what stops the
    /// process. A version seen but not followed yet is looked up again. No rebuild
    /// starts, and so nothing is saved, before every project is registered. An unparsable file is
    /// moved aside and nothing is restored. Returns the number of restored projects.
    pub fn restore(self: &Arc<Self>) -> anyhow::Result<usize> {
        let projects = resource::read_registry(&self.data_dir, self.clock.now_unix_secs())?;
        let count = projects.len();
        let mut outdated = Vec::new();
        let mut missing = Vec::new();
        let mut unfollowed = Vec::new();
        for mut project in projects {
            let graph_path = self.graph_path(&project.id);
            let cut_off = resource::cut_off_path(&self.data_dir, &project.id);
            if version_unfollowed(&project) {
                unfollowed.push(project.id.clone());
            }
            let root = self.root_of(&project);
            let root_required = matches!(project.source, ProjectSource::Path { .. });
            let loaded = (graph_path.exists() && (!root_required || root.exists()))
                .then(|| hoshizora_core::load(&graph_path).ok())
                .flatten();
            match loaded {
                Some(graph) => {
                    let again = busy(project.status) && cut_off.exists();
                    let reason = if again {
                        project.status = ProjectStatus::Failed;
                        project.error = Some("the rebuild was cut off twice".into());
                        None
                    } else if graph.meta.indexer != hoshizora_core::INDEXER_VERSION {
                        Some("graph built by another hoshizora version")
                    } else if busy(project.status) {
                        if let Err(e) = std::fs::write(&cut_off, "") {
                            tracing::warn!(error = %e, "writing {}", cut_off.display());
                        }
                        Some("the last rebuild did not end")
                    } else if followed_ref(&project)
                        .is_some_and(|r| project.indexed_ref.as_deref().is_some_and(|i| i != r))
                    {
                        Some("graph built from another ref")
                    } else {
                        None
                    };
                    if reason.is_some() || project.status != ProjectStatus::Failed {
                        project.status = ProjectStatus::Ready;
                        project.error = None;
                    }
                    let state = ProjectState::new(
                        Q::from_graph(graph),
                        root,
                        self.config.clone(),
                        Arc::clone(&self.clock),
                    );
                    fill_counts(&mut project, &state, self.clock.as_ref());
                    if let Some(reason) = reason {
                        outdated.push((project.id.clone(), reason));
                    }
                    self.write().push(ProjectEntry {
                        project,
                        state: Some(state),
                    });
                }
                None => {
                    missing.push(project.id.clone());
                    project.status = initial_status(&project.source);
                    project.error = None;
                    self.write().push(ProjectEntry {
                        project,
                        state: None,
                    });
                }
            }
        }
        for (id, reason) in outdated {
            tracing::info!(project = id, reason, "reindexing");
            let _ = self.reindex(&id);
        }
        for id in missing {
            self.spawn_job(id);
        }
        for id in unfollowed {
            self.queue_version_check(&id);
        }
        Ok(count)
    }

    pub fn root_of(&self, project: &Project) -> PathBuf {
        match &project.source {
            ProjectSource::Git { .. } => self.repo_dir(&project.id),
            ProjectSource::Path { path } => PathBuf::from(path),
        }
    }

    fn unique_id(&self, base: &str) -> String {
        let projects = self.read();
        let taken = |id: &str| projects.iter().any(|e| e.project.id == id);
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base}-{n}"))
            .find(|id| !taken(id))
            .unwrap_or_default()
    }

    /// Registers a loaded graph as a ready project at `position` (or at the end).
    pub fn insert_ready(
        &self,
        mut project: Project,
        queries: Q,
        root: PathBuf,
        position: Option<usize>,
    ) -> Project {
        let state = ProjectState::new(queries, root, self.config.clone(), Arc::clone(&self.clock));
        project.status = ProjectStatus::Ready;
        project.error = None;
        fill_counts(&mut project, &state, self.clock.as_ref());
        let stored = self.graph_path(&project.id);
        if !stored.exists()
            && let Err(e) = stored
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(anyhow::Error::from)
                .and_then(|()| hoshizora_core::save(state.queries.graph(), &stored))
        {
            tracing::warn!(error = %e, "saving {}", stored.display());
        }
        {
            let mut projects = self.write();
            projects.retain(|e| e.project.id != project.id);
            let entry = ProjectEntry {
                project: project.clone(),
                state: Some(state),
            };
            match position {
                Some(i) if i <= projects.len() => projects.insert(i, entry),
                _ => projects.push(entry),
            }
        }
        self.persist();
        project
    }

    /// Registers a git project and starts cloning + indexing it. Declaring a URL that is
    /// already registered merges the declared name, services and ref into it (a changed ref
    /// queues a rebuild) and leaves its clone and graph alone.
    pub fn add_git(self: &Arc<Self>, req: AddProject) -> Result<Project, AppError> {
        let url = req.url.trim().to_string();
        git::validate_url(&url, self.git.allow_file_urls).map_err(AppError::bad_request)?;
        let declared_ref = req.r#ref.filter(|r| !r.is_empty());
        if let Some(r) = declared_ref.as_deref() {
            git::validate_ref(r).map_err(AppError::bad_request)?;
        }
        let name = req.name.filter(|n| !n.trim().is_empty());
        let key = git::same_repo_key(&url);
        let merged = {
            let mut projects = self.write();
            let entry = projects.iter_mut().find(|e| match &e.project.source {
                ProjectSource::Git { url: u, .. } => git::same_repo_key(u) == key,
                ProjectSource::Path { .. } => false,
            });
            entry.map(|e| {
                let mut changed = false;
                let mut ref_changed = false;
                if let Some(n) = &name
                    && e.project.name != *n
                {
                    e.project.name = n.clone();
                    changed = true;
                }
                if !req.services.is_empty() && e.project.services != req.services {
                    e.project.services = req.services.clone();
                    changed = true;
                }
                if let ProjectSource::Git { r#ref, .. } = &mut e.project.source
                    && *r#ref != declared_ref
                {
                    *r#ref = declared_ref.clone();
                    e.project.tracked_ref = None;
                    changed = true;
                    ref_changed = true;
                }
                (e.project.clone(), changed, ref_changed)
            })
        };
        if let Some((existing, changed, ref_changed)) = merged {
            if changed {
                self.persist();
            }
            if ref_changed {
                tracing::info!(project = existing.id, "declared ref changed, reindexing");
                return Ok(self.reindex(&existing.id).unwrap_or_else(|_| {
                    self.queue_version_check(&existing.id);
                    existing
                }));
            }
            return Ok(existing);
        }
        let id = self.unique_id(&git::slug_for_url(&url));
        let project = Project {
            name: name.unwrap_or_else(|| id.clone()),
            id: id.clone(),
            source: ProjectSource::Git {
                url,
                r#ref: declared_ref,
            },
            status: ProjectStatus::Cloning,
            error: None,
            commit: None,
            indexed_at: None,
            nodes: 0,
            edges: 0,
            services: req.services,
            tracked_ref: None,
            indexed_ref: None,
            seen_version: None,
            recent_versions: Vec::new(),
            auto_refresh: false,
        };
        self.write().push(ProjectEntry {
            project: project.clone(),
            state: None,
        });
        self.persist();
        self.spawn_job(id);
        Ok(project)
    }

    /// Registers a local source tree and indexes it in the background.
    pub fn add_path(
        self: &Arc<Self>,
        path: &Path,
        name: Option<String>,
    ) -> anyhow::Result<Project> {
        let path = path
            .canonicalize()
            .with_context(|| format!("project path {}", path.display()))?;
        let existing = {
            let mut projects = self.write();
            let entry = projects.iter_mut().find(|e| match &e.project.source {
                ProjectSource::Path { path: p } => Path::new(p) == path,
                ProjectSource::Git { .. } => false,
            });
            entry.map(|e| {
                let renamed = name.as_ref().is_some_and(|n| e.project.name != *n);
                if let (true, Some(n)) = (renamed, &name) {
                    e.project.name = n.clone();
                }
                (e.project.clone(), renamed)
            })
        };
        if let Some((existing, renamed)) = existing {
            if renamed {
                self.persist();
            }
            return Ok(existing);
        }
        let id = self.unique_id(&path_slug(&path));
        let project = Project {
            name: name.unwrap_or_else(|| id.clone()),
            id: id.clone(),
            source: ProjectSource::Path {
                path: path.display().to_string(),
            },
            status: ProjectStatus::Indexing,
            error: None,
            commit: None,
            indexed_at: None,
            nodes: 0,
            edges: 0,
            services: Vec::new(),
            tracked_ref: None,
            indexed_ref: None,
            seen_version: None,
            recent_versions: Vec::new(),
            auto_refresh: false,
        };
        self.write().push(ProjectEntry {
            project: project.clone(),
            state: None,
        });
        self.persist();
        self.spawn_job(id);
        Ok(project)
    }

    /// Records the `service.version` spans routed to `id` carry; a change of the newest recent
    /// version queues a remote check so a git project without a declared ref can move to the
    /// matching tag.
    pub fn note_version(self: &Arc<Self>, id: &str, version: &str) {
        let now = self.clock.now_unix_secs();
        let Some(changed) = self.observe_version(id, version, now) else {
            return;
        };
        self.queue_save();
        if changed {
            self.queue_version_check(id);
        }
    }

    /// Saves the registry shortly, once for all calls made meanwhile: callers are on the span
    /// ingest path.
    fn queue_save(self: &Arc<Self>) {
        if self.save_queued.swap(true, Ordering::SeqCst) {
            return;
        }
        let state = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(SAVE_DELAY).await;
            state.save_queued.store(false, Ordering::SeqCst);
            let _ = tokio::task::spawn_blocking(move || state.persist()).await;
        });
    }

    /// Saves now what [`Self::queue_save`] still holds back.
    pub fn flush(&self) {
        if self.save_queued.load(Ordering::SeqCst) {
            self.persist();
        }
    }

    fn queue_version_check(self: &Arc<Self>, id: &str) {
        let first = self
            .version_checks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string());
        if !first {
            return;
        }
        let state = Arc::clone(self);
        let id = id.to_string();
        tokio::spawn(async move {
            let slot = state.refresh_slot.lock().await;
            state
                .version_checks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            if let Err(e) = state.check_remote(&id).await {
                tracing::warn!(project = id, error = %e, "checking remote for new version");
                state.note_recheck(&id);
            }
            drop(slot);
        });
    }

    /// Updates the recent versions of `id`: `None` when nothing needs saving, otherwise whether
    /// the followed version changed. The version comes from any span sender, so one that is long
    /// or does not parse is ignored and only the last seen are kept.
    fn observe_version(&self, id: &str, version: &str, now: u64) -> Option<bool> {
        if version.len() > VERSION_MAX_BYTES || parse_version(version).is_none() {
            return None;
        }
        let mut projects = self.write();
        let project = &mut projects.iter_mut().find(|e| e.project.id == id)?.project;
        let recent = &mut project.recent_versions;
        let mut dirty = false;
        if recent.is_empty()
            && let Some(seen) = &project.seen_version
        {
            recent.push(SeenVersion {
                version: seen.clone(),
                last_seen: now,
            });
            dirty = true;
        }
        match recent.iter_mut().find(|v| v.version == version) {
            Some(v) if now.saturating_sub(v.last_seen) >= VERSION_TOUCH_SECS => {
                v.last_seen = now;
                dirty = true;
            }
            Some(_) => {}
            None => {
                recent.push(SeenVersion {
                    version: version.to_string(),
                    last_seen: now,
                });
                dirty = true;
            }
        }
        let before = recent.len();
        recent
            .retain(|v| v.version == version || now.saturating_sub(v.last_seen) < VERSION_TTL_SECS);
        while recent.len() > VERSIONS_KEPT
            && let Some(oldest) = (0..recent.len())
                .filter(|&i| recent[i].version != version)
                .min_by_key(|&i| recent[i].last_seen)
        {
            recent.remove(oldest);
        }
        dirty |= recent.len() != before;
        let newest = recent
            .iter()
            .max_by(|a, b| compare_versions(&a.version, &b.version))
            .map(|v| v.version.clone());
        let changed = newest != project.seen_version;
        project.seen_version = newest;
        (dirty || changed).then_some(changed)
    }

    /// Checks the remote of a git project: adopts the tag matching `seen_version` when the
    /// project has no declared ref, then queues a rebuild if the tracked ref no longer points
    /// at the indexed commit. A project that failed on a transient git error is rebuilt instead.
    /// Checks run one at a time.
    pub async fn refresh_project(self: &Arc<Self>, id: &str) -> anyhow::Result<Refresh> {
        let _slot = self.refresh_slot.lock().await;
        self.check_remote(id).await
    }

    /// [`Self::refresh_project`] for a caller holding `refresh_slot`.
    async fn check_remote(self: &Arc<Self>, id: &str) -> anyhow::Result<Refresh> {
        let project = self.idle(id).context("project was removed")?;
        let ProjectSource::Git {
            url,
            r#ref: declared,
        } = &project.source
        else {
            return Ok(Refresh::Skipped);
        };
        if busy(project.status) {
            return Ok(Refresh::Skipped);
        }
        if transient_failure(&project) {
            tracing::info!(project = id, "retrying after a transient git failure");
            self.reindex(id)
                .map_err(|e| anyhow::anyhow!("{}", e.message))?;
            return Ok(Refresh::Reindexing);
        }
        if declared.is_none()
            && let Some(version) = &project.seen_version
        {
            let tags = version_tags(version);
            if !tags
                .iter()
                .any(|t| project.tracked_ref.as_deref() == Some(t))
            {
                for tag in &tags {
                    let Some(commit) = self.remote.ls_remote(&self.git, url, tag).await? else {
                        continue;
                    };
                    tracing::info!(project = id, tag, version, "following deployed version");
                    let built = project.commit.as_deref() == Some(commit.as_str());
                    self.set_tracked_ref(id, tag, built);
                    if built {
                        return Ok(Refresh::Unchanged);
                    }
                    self.reindex(id)
                        .map_err(|e| anyhow::anyhow!("{}", e.message))?;
                    return Ok(Refresh::Reindexing);
                }
            }
        }
        let tracked = followed_ref(&project).unwrap_or("HEAD");
        let commit = self
            .remote
            .ls_remote(&self.git, url, tracked)
            .await?
            .with_context(|| format!("remote has no ref {tracked}"))?;
        if project.commit.as_deref() == Some(commit.as_str()) {
            return Ok(Refresh::Unchanged);
        }
        tracing::info!(
            project = id,
            r#ref = tracked,
            commit,
            "ref moved, reindexing"
        );
        self.reindex(id)
            .map_err(|e| anyhow::anyhow!("{}", e.message))?;
        Ok(Refresh::Reindexing)
    }

    /// The project; one that is busy is also noted for a check when its job ends. The note
    /// comes before the look at the status, which the job sets before it looks for the note.
    fn idle(&self, id: &str) -> Option<Project> {
        self.note_recheck(id);
        let project = self.get(id);
        if !project.as_ref().is_some_and(|p| busy(p.status)) {
            self.take_recheck(id);
        }
        project
    }

    fn note_recheck(&self, id: &str) {
        self.recheck
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string());
    }

    fn take_recheck(&self, id: &str) -> bool {
        self.recheck
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
    }

    pub async fn refresh_all(self: &Arc<Self>) {
        let rechecks = self
            .recheck
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let ids: Vec<String> = self
            .read()
            .iter()
            .filter(|e| matches!(e.project.source, ProjectSource::Git { .. }))
            .filter(|e| {
                e.project.auto_refresh
                    || transient_failure(&e.project)
                    || rechecks.contains(&e.project.id)
            })
            .map(|e| e.project.id.clone())
            .collect();
        for id in ids {
            if let Err(e) = self.refresh_project(&id).await {
                tracing::warn!(project = id, error = %e, "checking remote");
                if rechecks.contains(&id) {
                    self.note_recheck(&id);
                }
            }
        }
    }

    /// Checks the remote of every git project with `auto_refresh` every `interval`, and retries
    /// every git project that failed on a transient error.
    pub fn spawn_refresh(self: &Arc<Self>, interval: Duration) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(interval).await;
                state.refresh_all().await;
            }
        });
    }

    pub fn update(&self, id: &str, req: UpdateProject) -> Result<Project, AppError> {
        let project = {
            let mut projects = self.write();
            let entry = projects
                .iter_mut()
                .find(|e| e.project.id == id)
                .ok_or_else(|| AppError::not_found("project"))?;
            if let Some(on) = req.auto_refresh {
                if on && matches!(entry.project.source, ProjectSource::Path { .. }) {
                    return Err(AppError::bad_request(
                        "a path project has no remote to refresh from",
                    ));
                }
                entry.project.auto_refresh = on;
            }
            entry.project.clone()
        };
        self.persist();
        Ok(project)
    }

    /// Follows `ref` from now on; `built` when the graph already is of its commit.
    fn set_tracked_ref(&self, id: &str, r#ref: &str, built: bool) {
        if let Some(entry) = self.write().iter_mut().find(|e| e.project.id == id) {
            entry.project.tracked_ref = Some(r#ref.to_string());
            if built {
                entry.project.indexed_ref = Some(r#ref.to_string());
            }
        }
        self.persist();
    }

    pub fn reindex(self: &Arc<Self>, id: &str) -> Result<Project, AppError> {
        let project = {
            let mut projects = self.write();
            let entry = projects
                .iter_mut()
                .find(|e| e.project.id == id)
                .ok_or_else(|| AppError::not_found("project"))?;
            if busy(entry.project.status) {
                return Err(AppError::not_ready(
                    entry.project.status,
                    "project is already being rebuilt",
                ));
            }
            entry.project.status = initial_status(&entry.project.source);
            entry.project.error = None;
            entry.project.clone()
        };
        self.persist();
        self.spawn_job(id.to_string());
        Ok(project)
    }

    /// Unregisters an idle project and deletes its clone, graph and saved stats. The registry
    /// lock is held while deleting so the id cannot be registered again before its files are gone.
    pub fn remove(&self, id: &str) -> Result<(), AppError> {
        {
            let mut projects = self.write();
            let i = projects
                .iter()
                .position(|e| e.project.id == id)
                .ok_or_else(|| AppError::not_found("project"))?;
            let status = projects[i].project.status;
            if busy(status) {
                return Err(AppError::not_ready(
                    status,
                    "project is being cloned or indexed",
                ));
            }
            let removed = projects.remove(i);
            if let Some(state) = &removed.state {
                state.stop_persisting();
            }
            let cloned = matches!(removed.project.source, ProjectSource::Git { .. });
            resource::delete_files(&self.data_dir, id, cloned);
        }
        self.persist();
        Ok(())
    }

    /// Deletes the clone of an idle git project; the registration and graph stay, and the next
    /// reindex clones again. The registry lock is held while deleting so no job can start on
    /// the half-removed tree.
    pub fn purge(&self, id: &str) -> Result<Purged, AppError> {
        let projects = self.write();
        let entry = projects
            .iter()
            .find(|e| e.project.id == id)
            .ok_or_else(|| AppError::not_found("project"))?;
        self.purge_entry(entry)
    }

    fn purge_entry(&self, entry: &ProjectEntry<Q>) -> Result<Purged, AppError> {
        let project = &entry.project;
        if matches!(project.source, ProjectSource::Path { .. }) {
            return Err(AppError::bad_request(
                "a path project has no clone to purge",
            ));
        }
        if busy(project.status) {
            return Err(AppError::not_ready(
                project.status,
                "project is being cloned or indexed",
            ));
        }
        let dir = self.repo_dir(&project.id);
        let freed_bytes = dir_size(&dir);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| AppError::internal(format!("{e}")))?;
        }
        Ok(Purged {
            id: project.id.clone(),
            freed_bytes,
        })
    }

    /// Purges every git project that is not cloning or indexing.
    pub fn purge_all(&self) -> PurgeReport {
        let projects = self.write();
        let purged: Vec<Purged> = projects
            .iter()
            .filter(|e| matches!(e.project.source, ProjectSource::Git { .. }))
            .filter(|e| !busy(e.project.status))
            .filter_map(|e| self.purge_entry(e).ok())
            .collect();
        PurgeReport {
            freed_bytes: purged.iter().map(|p| p.freed_bytes).sum(),
            projects: purged,
        }
    }

    /// Walks `repos/` and `graphs/`, so it costs a directory traversal per clone; the project
    /// list itself never pays for it.
    pub fn storage(&self) -> Storage {
        let projects: Vec<ProjectStorage> = self
            .list()
            .iter()
            .map(|p| {
                let clone_bytes = match p.source {
                    ProjectSource::Git { .. } => {
                        let dir = self.repo_dir(&p.id);
                        dir.exists().then(|| dir_size(&dir))
                    }
                    ProjectSource::Path { .. } => None,
                };
                ProjectStorage {
                    id: p.id.clone(),
                    clone_bytes,
                    graph_bytes: dir_size(&self.graph_path(&p.id)),
                }
            })
            .collect();
        Storage {
            clone_bytes: projects.iter().filter_map(|p| p.clone_bytes).sum(),
            graph_bytes: projects.iter().map(|p| p.graph_bytes).sum(),
            disk: disk_space(&self.data_dir),
            projects,
        }
    }

    fn set_status(&self, id: &str, status: ProjectStatus, error: Option<String>) {
        if let Some(entry) = self.write().iter_mut().find(|e| e.project.id == id) {
            entry.project.status = status;
            entry.project.error = error;
        }
        self.persist();
    }

    fn spawn_job(self: &Arc<Self>, id: String) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            match state.run_job(&id).await {
                Ok(()) => tracing::info!(project = id, "project ready"),
                Err(e) => {
                    tracing::warn!(project = id, error = %e, "project failed");
                    state.set_status(&id, ProjectStatus::Failed, Some(e.to_string()));
                }
            }
            let _ = std::fs::remove_file(resource::cut_off_path(&state.data_dir, &id));
            if state.take_recheck(&id) {
                state.queue_version_check(&id);
            }
        });
    }

    async fn run_job(self: &Arc<Self>, id: &str) -> anyhow::Result<()> {
        let project = self.get(id).context("project was removed")?;
        let root = self.root_of(&project);
        let mut commit = None;
        let mut indexed_ref = None;
        if let ProjectSource::Git { url, .. } = &project.source {
            let _slot = self.clone_slot.lock().await;
            let project = self.get(id).context("project was removed")?;
            let ProjectSource::Git { r#ref, .. } = &project.source else {
                anyhow::bail!("project was replaced");
            };
            let r#ref = project.tracked_ref.as_deref().or(r#ref.as_deref());
            self.set_status(id, ProjectStatus::Cloning, None);
            let updated = if root.join(".git").exists() {
                match git::update(&self.git, url, r#ref, &root).await {
                    // Shallow fetches pile up in `.git`; a fresh clone holds one commit.
                    Err(e) if e.is::<LimitExceeded>() => {
                        tracing::info!(project = id, error = %e, "cloning again");
                        false
                    }
                    result => result.map(|()| true)?,
                }
            } else {
                false
            };
            if !updated {
                let _ = std::fs::remove_dir_all(&root);
                git::clone(&self.git, url, r#ref, &root).await?;
            }
            commit = Some(git::head(&self.git, &root).await?);
            indexed_ref = Some(r#ref.unwrap_or("HEAD").to_string());
        }
        let _slot = self.index_slot.lock().await;
        if self.get(id).is_none() {
            anyhow::bail!("project was removed");
        }
        self.set_status(id, ProjectStatus::Indexing, None);
        let indexer = Arc::clone(&self.indexer);
        let graph_path = self.graph_path(id);
        let index_root = root.clone();
        let config = self.config.clone();
        let clock = Arc::clone(&self.clock);
        let state = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let graph = indexer(&index_root, &graph_path)?;
            Ok(ProjectState::new(
                Q::from_graph(graph),
                index_root,
                config,
                clock,
            ))
        })
        .await
        .context("index task panicked")??;
        if let Ok(previous) = self.project_state(Some(id)) {
            previous.persist_stats(&resource::stats_path(&self.data_dir, id));
        }
        let mut projects = self.write();
        let entry = projects
            .iter_mut()
            .find(|e| e.project.id == id)
            .context("project was removed")?;
        entry.project.status = ProjectStatus::Ready;
        entry.project.error = None;
        entry.project.commit = commit;
        entry.project.indexed_ref = indexed_ref;
        entry.project.indexed_at = Some(self.clock.now_rfc3339());
        fill_counts(&mut entry.project, &state, self.clock.as_ref());
        entry.state = Some(state);
        drop(projects);
        self.dropping
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.persist();
        Ok(())
    }
}

/// A version not seen for this long no longer counts as deployed.
const VERSION_TTL_SECS: u64 = 24 * 3600;
/// `last_seen` is refreshed at most this often, which bounds `projects.json` writes.
const VERSION_TOUCH_SECS: u64 = 60;
const VERSIONS_KEPT: usize = 16;
const VERSION_MAX_BYTES: usize = 64;
const SAVE_DELAY: Duration = Duration::from_secs(5);

fn fill_counts<Q: GraphQueries>(project: &mut Project, state: &ProjectState<Q>, clock: &dyn Clock) {
    let graph = state.queries.graph();
    project.nodes = graph.nodes.len();
    project.edges = graph.edges.len();
    if project.indexed_at.is_none() {
        project.indexed_at = Some(clock.now_rfc3339());
    }
}

impl<Q: GraphQueries> AppState<Q> {
    /// Adds the project unless an equal URL or path is already registered; cloning and
    /// indexing run in the background either way.
    pub fn register(self: &Arc<Self>, spec: ProjectSpec) -> anyhow::Result<Project> {
        match spec {
            ProjectSpec::Git(req) => self
                .add_git(req)
                .map_err(|e| anyhow::anyhow!("{}", e.message)),
            ProjectSpec::Path { path, name } => self.add_path(&path, name),
        }
    }
}

#[cfg(test)]
mod tests;
