//! The project registry: `projects.json`, clones under `repos/`, graphs under `graphs/`, the
//! background clone + index jobs that move a project to `ready`, and the periodic remote check
//! that reindexes an opted-in git project when its tracked ref moves.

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
use hoshizora_runtime::atomic::write_atomic;
use tokio::sync::watch;

use crate::disk::{LimitExceeded, dir_size, disk_space};
use crate::git::{self, GitOptions};
use crate::queries::GraphQueries;
use crate::server::{AppError, ProjectState};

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

    fn registry_path(&self) -> PathBuf {
        self.data_dir.join("projects.json")
    }

    pub fn repo_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("repos").join(id)
    }

    pub fn graph_path(&self, id: &str) -> PathBuf {
        self.data_dir.join("graphs").join(format!("{id}.json"))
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
            |projects| {
                std::fs::create_dir_all(&self.data_dir)?;
                write_atomic(&self.registry_path(), &serde_json::to_vec_pretty(projects)?)?;
                Ok(())
            },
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
    /// the background. An unparsable file is moved aside and nothing is restored. Returns the
    /// number of restored projects.
    pub fn restore(self: &Arc<Self>) -> anyhow::Result<usize> {
        let path = self.registry_path();
        if !path.exists() {
            return Ok(0);
        }
        let bytes = std::fs::read(&path).with_context(|| path.display().to_string())?;
        let projects: Vec<Project> = match serde_json::from_slice(&bytes) {
            Ok(projects) => projects,
            Err(e) => {
                let aside = move_aside(&path, self.clock.now_unix_secs())
                    .with_context(|| format!("moving corrupt {} aside", path.display()))?;
                tracing::error!(
                    error = %e,
                    moved_to = %aside.display(),
                    "projects.json is corrupt, starting with an empty registry"
                );
                return Ok(0);
            }
        };
        let count = projects.len();
        for mut project in projects {
            let graph_path = self.graph_path(&project.id);
            let root = self.root_of(&project);
            let root_required = matches!(project.source, ProjectSource::Path { .. });
            let loaded = (graph_path.exists() && (!root_required || root.exists()))
                .then(|| hoshizora_core::load(&graph_path).ok())
                .flatten();
            match loaded {
                Some(graph) => {
                    let stale = graph.meta.indexer != hoshizora_core::INDEXER_VERSION;
                    project.status = ProjectStatus::Ready;
                    project.error = None;
                    let state = ProjectState::new(
                        Q::from_graph(graph),
                        root,
                        self.config.clone(),
                        Arc::clone(&self.clock),
                    );
                    fill_counts(&mut project, &state, self.clock.as_ref());
                    let id = project.id.clone();
                    self.write().push(ProjectEntry {
                        project,
                        state: Some(state),
                    });
                    if stale {
                        tracing::info!(
                            project = id,
                            "graph built by another hoshizora version, reindexing"
                        );
                        let _ = self.reindex(&id);
                    }
                }
                None => {
                    let id = project.id.clone();
                    project.status = initial_status(&project.source);
                    project.error = None;
                    self.write().push(ProjectEntry {
                        project,
                        state: None,
                    });
                    self.spawn_job(id);
                }
            }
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
                return Ok(self.reindex(&existing.id).unwrap_or(existing));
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
        let project = self.get(id).context("project was removed")?;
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
                    self.set_tracked_ref(id, Some(tag.clone()));
                    if project.commit.as_deref() == Some(commit.as_str()) {
                        return Ok(Refresh::Unchanged);
                    }
                    self.reindex(id)
                        .map_err(|e| anyhow::anyhow!("{}", e.message))?;
                    return Ok(Refresh::Reindexing);
                }
            }
        }
        let tracked = project
            .tracked_ref
            .as_deref()
            .or(declared.as_deref())
            .unwrap_or("HEAD");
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

    pub async fn refresh_all(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .read()
            .iter()
            .filter(|e| matches!(e.project.source, ProjectSource::Git { .. }))
            .filter(|e| e.project.auto_refresh || transient_failure(&e.project))
            .map(|e| e.project.id.clone())
            .collect();
        for id in ids {
            if let Err(e) = self.refresh_project(&id).await {
                tracing::warn!(project = id, error = %e, "checking remote");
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

    fn set_tracked_ref(&self, id: &str, r#ref: Option<String>) {
        if let Some(entry) = self.write().iter_mut().find(|e| e.project.id == id) {
            entry.project.tracked_ref = r#ref;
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
            remove_with_siblings(&self.graph_path(id));
            remove_with_siblings(&crate::server::stats_path(&self.data_dir, id));
            if matches!(removed.project.source, ProjectSource::Git { .. }) {
                let _ = std::fs::remove_dir_all(self.repo_dir(id));
            }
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
            previous.persist_stats(&crate::server::stats_path(&self.data_dir, id));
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

/// A version not seen for this long no longer counts as deployed.
const VERSION_TTL_SECS: u64 = 24 * 3600;
/// `last_seen` is refreshed at most this often, which bounds `projects.json` writes.
const VERSION_TOUCH_SECS: u64 = 60;
const VERSIONS_KEPT: usize = 16;
const VERSION_MAX_BYTES: usize = 64;
const SAVE_DELAY: Duration = Duration::from_secs(5);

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

fn parse_version(v: &str) -> Option<([u64; 3], Vec<&str>)> {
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

fn transient_failure(project: &Project) -> bool {
    project.status == ProjectStatus::Failed
        && matches!(project.source, ProjectSource::Git { .. })
        && project.error.as_deref().is_some_and(git::is_transient)
}

fn busy(status: ProjectStatus) -> bool {
    matches!(status, ProjectStatus::Cloning | ProjectStatus::Indexing)
}

fn initial_status(source: &ProjectSource) -> ProjectStatus {
    match source {
        ProjectSource::Git { .. } => ProjectStatus::Cloning,
        ProjectSource::Path { .. } => ProjectStatus::Indexing,
    }
}

fn fill_counts<Q: GraphQueries>(project: &mut Project, state: &ProjectState<Q>, clock: &dyn Clock) {
    let graph = state.queries.graph();
    project.nodes = graph.nodes.len();
    project.edges = graph.edges.len();
    if project.indexed_at.is_none() {
        project.indexed_at = Some(clock.now_rfc3339());
    }
}

pub fn path_slug(path: &Path) -> String {
    git::slugify(
        &path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

/// Looks like a git URL rather than a local path (`--project` accepts both).
pub fn is_url(spec: &str) -> bool {
    git::validate_url(spec, true).is_ok()
}

/// One project to register at startup: a git URL with the same fields as the add API, or a
/// local source tree.
#[derive(Debug, Clone, PartialEq)]
pub enum ProjectSpec {
    Git(AddProject),
    Path { path: PathBuf, name: Option<String> },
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

#[derive(serde::Deserialize)]
struct SpecEntry {
    url: Option<String>,
    path: Option<PathBuf>,
    r#ref: Option<String>,
    name: Option<String>,
    #[serde(default)]
    services: Vec<String>,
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
mod tests {
    use super::*;

    fn unique() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    fn git_spec(url: &str, r#ref: Option<&str>, name: Option<&str>) -> ProjectSpec {
        ProjectSpec::Git(AddProject {
            url: url.into(),
            r#ref: r#ref.map(Into::into),
            name: name.map(Into::into),
            services: Vec::new(),
        })
    }

    #[test]
    fn specs() {
        assert_eq!(
            parse_spec("https://github.com/a/b").unwrap(),
            git_spec("https://github.com/a/b", None, None)
        );
        assert_eq!(
            parse_spec("https://github.com/a/b@v1.2").unwrap(),
            git_spec("https://github.com/a/b", Some("v1.2"), None)
        );
        assert_eq!(
            parse_spec("mini-redis=https://github.com/tokio-rs/mini-redis@master").unwrap(),
            git_spec(
                "https://github.com/tokio-rs/mini-redis",
                Some("master"),
                Some("mini-redis")
            )
        );
        assert_eq!(
            parse_spec("git@github.com:a/b.git").unwrap(),
            git_spec("git@github.com:a/b.git", None, None)
        );
        assert_eq!(
            parse_spec("ssh://git@host/a/b@main").unwrap(),
            git_spec("ssh://git@host/a/b", Some("main"), None)
        );
        assert_eq!(
            parse_spec("docs=./src").unwrap(),
            ProjectSpec::Path {
                path: "./src".into(),
                name: Some("docs".into())
            }
        );
        assert_eq!(
            parse_spec("/tmp/repo").unwrap(),
            ProjectSpec::Path {
                path: "/tmp/repo".into(),
                name: None
            }
        );
        assert!(parse_spec("").is_err());
        assert!(parse_spec("https://github.com/a/b@--bad").is_err());
    }

    #[test]
    fn specs_file() {
        let dir = std::env::temp_dir().join(format!("hoshizora-specs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("projects.json");
        std::fs::write(
            &file,
            r#"[{"url":"https://github.com/a/b","ref":"main","services":["b"]},{"path":"/tmp/x","name":"x"}]"#,
        )
        .unwrap();
        let specs = load_specs_file(&file).unwrap();
        assert_eq!(specs.len(), 2);
        assert!(
            matches!(&specs[0], ProjectSpec::Git(a) if a.services == ["b"] && a.r#ref.as_deref() == Some("main"))
        );
        assert!(matches!(&specs[1], ProjectSpec::Path { name: Some(n), .. } if n == "x"));
        std::fs::write(&file, r#"[{"name":"nothing"}]"#).unwrap();
        assert!(load_specs_file(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn configured_projects_are_registered_once_and_indexed() {
        let dir = std::env::temp_dir().join(format!(
            "hoshizora-configured-{}-{}",
            std::process::id(),
            unique()
        ));
        let work = dir.join("work");
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(&work)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "one"]);

        let indexer = in_process(|root| crate::build_graph(root, None, None));
        let make_state = || {
            AppState::<crate::queries::GraphIndex>::new(
                dir.join("data"),
                Arc::clone(&indexer),
                RuntimeConfig::default(),
                GitOptions {
                    allow_file_urls: true,
                    timeout: Some(std::time::Duration::from_secs(60)),
                    ..Default::default()
                },
                fake_clock(),
            )
        };
        let url = format!("file://{}", work.display());
        let specs = vec![
            parse_spec(&format!("example={url}@main")).unwrap(),
            ProjectSpec::Path {
                path: work.clone(),
                name: None,
            },
        ];

        let state = make_state();
        for spec in specs.clone() {
            state.register(spec).unwrap();
        }
        for spec in specs.clone() {
            state.register(spec).unwrap();
        }
        let listed = state.list();
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0].name, "example");
        let opts = GitOptions {
            allow_file_urls: true,
            ..Default::default()
        };
        let remote_main = git::ls_remote(&opts, &url, "main").await.unwrap();
        assert_eq!(
            remote_main,
            git::ls_remote(&opts, &url, "HEAD").await.unwrap()
        );
        assert!(remote_main.is_some_and(|sha| sha.len() == 40));
        assert_eq!(git::ls_remote(&opts, &url, "nope").await.unwrap(), None);
        assert!(
            matches!(&listed[0].source, ProjectSource::Git { r#ref: Some(r), .. } if r == "main")
        );
        settle(&state).await;
        for p in state.list() {
            assert_eq!(p.status, ProjectStatus::Ready, "{:?}", p.error);
            assert!(p.nodes > 0);
        }

        let restarted = make_state();
        assert_eq!(restarted.restore().unwrap(), 2);
        assert!(
            restarted
                .list()
                .iter()
                .all(|p| p.status == ProjectStatus::Ready),
            "same-version graphs are not rebuilt"
        );
        for spec in specs {
            restarted.register(spec).unwrap();
        }
        assert_eq!(restarted.list().len(), 2);

        let ids: Vec<String> = restarted.list().into_iter().map(|p| p.id).collect();
        for id in &ids {
            let path = restarted.graph_path(id);
            let mut graph = hoshizora_core::load(&path).unwrap();
            assert_eq!(graph.meta.indexer, hoshizora_core::INDEXER_VERSION);
            graph.meta.indexer = "0.0.0".into();
            std::fs::write(&path, serde_json::to_vec(&graph).unwrap()).unwrap();
        }
        let upgraded = make_state();
        assert_eq!(upgraded.restore().unwrap(), 2);
        assert!(
            upgraded
                .list()
                .iter()
                .all(|p| p.status != ProjectStatus::Ready),
            "graphs from another version are rebuilt"
        );
        assert!(upgraded.get(&ids[0]).is_some());
        settle(&upgraded).await;
        for id in &ids {
            let graph = hoshizora_core::load(&upgraded.graph_path(id)).unwrap();
            assert_eq!(graph.meta.indexer, hoshizora_core::INDEXER_VERSION);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct FakeRemote {
        refs: std::sync::Mutex<std::collections::HashMap<String, String>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl FakeRemote {
        fn new(refs: &[(&str, &str)]) -> Arc<Self> {
            Arc::new(Self {
                refs: std::sync::Mutex::new(
                    refs.iter()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect(),
                ),
                calls: std::sync::atomic::AtomicUsize::new(0),
            })
        }

        fn set(&self, r#ref: &str, commit: &str) {
            self.refs
                .lock()
                .unwrap()
                .insert(r#ref.into(), commit.into());
        }

        fn calls(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl Remote for FakeRemote {
        fn ls_remote<'a>(
            &'a self,
            _git: &'a GitOptions,
            _url: &'a str,
            r#ref: &'a str,
        ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<String>>> + Send + 'a>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let found = self.refs.lock().unwrap().get(r#ref).cloned();
            Box::pin(async move { Ok(found) })
        }
    }

    fn fake_state(remote: Arc<FakeRemote>) -> Arc<AppState<crate::queries::GraphIndex>> {
        let dir = std::env::temp_dir().join(format!(
            "hoshizora-remote-{}-{}",
            std::process::id(),
            unique()
        ));
        AppState::with_remote(
            dir,
            in_process(|_| Ok(Graph::default())),
            RuntimeConfig::default(),
            GitOptions {
                allow_file_urls: true,
                ..Default::default()
            },
            remote,
            fake_clock(),
        )
    }

    async fn settle<Q: GraphQueries>(state: &AppState<Q>) {
        let settled = |list: &[Project]| {
            list.iter()
                .all(|p| matches!(p.status, ProjectStatus::Ready | ProjectStatus::Failed))
        };
        tokio::time::timeout(
            std::time::Duration::from_secs(120),
            state.wait_until(settled),
        )
        .await
        .expect("projects never settled");
    }

    fn fake_clock() -> Arc<dyn Clock> {
        Arc::new(hoshizora_model::clock::FakeClock::at_secs(1_800_000_000))
    }

    #[tokio::test]
    async fn a_slow_clone_does_not_hold_up_indexing() {
        let state = fake_state(FakeRemote::new(&[]));
        std::fs::create_dir_all(&state.data_dir).unwrap();
        let cloning = state.clone_slot.lock().await;
        let git = state
            .register(git_spec("file:///nowhere/a/b", None, None))
            .unwrap();
        let dir = state.data_dir.clone();
        let path = state.add_path(&dir, None).unwrap();
        tokio::time::timeout(
            Duration::from_secs(60),
            state.wait_until(|list| {
                list.iter()
                    .any(|p| p.id == path.id && p.status == ProjectStatus::Ready)
            }),
        )
        .await
        .expect("indexing waited for the clone");
        assert_eq!(state.get(&git.id).unwrap().status, ProjectStatus::Cloning);
        drop(cloning);
        settle(&state).await;
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    /// A ready git project at `commit`, inserted without cloning anything.
    fn ready_git(
        state: &Arc<AppState<crate::queries::GraphIndex>>,
        url: &str,
        r#ref: Option<&str>,
        commit: &str,
    ) -> Project {
        let id = git::slug_for_url(url);
        let project = Project {
            name: id.clone(),
            id: id.clone(),
            source: ProjectSource::Git {
                url: url.into(),
                r#ref: r#ref.map(Into::into),
            },
            status: ProjectStatus::Ready,
            error: None,
            commit: Some(commit.into()),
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
        let root = state.repo_dir(&id);
        state.insert_ready(
            project,
            crate::queries::GraphIndex::new(Graph::default()),
            root,
            None,
        )
    }

    #[tokio::test]
    async fn declared_metadata_merges_into_existing_registration() {
        let state = fake_state(FakeRemote::new(&[]));
        let url = "file:///nowhere/a/b";
        let existing = ready_git(&state, url, None, "abc");
        assert!(existing.services.is_empty());

        let merged = state
            .add_git(AddProject {
                url: url.into(),
                r#ref: None,
                name: Some("renamed".into()),
                services: vec!["b".into()],
            })
            .unwrap();
        assert_eq!(merged.id, existing.id);
        assert_eq!(merged.name, "renamed");
        assert_eq!(merged.services, vec!["b".to_string()]);
        assert_eq!(merged.status, ProjectStatus::Ready, "same ref: no rebuild");
        assert_eq!(merged.commit.as_deref(), Some("abc"));

        let kept = state
            .add_git(AddProject {
                url: url.into(),
                r#ref: None,
                name: None,
                services: Vec::new(),
            })
            .unwrap();
        assert_eq!(
            kept.services,
            vec!["b".to_string()],
            "empty declaration keeps services"
        );
        assert_eq!(kept.name, "renamed");

        let saved: Vec<Project> =
            serde_json::from_slice(&std::fs::read(state.data_dir.join("projects.json")).unwrap())
                .unwrap();
        assert_eq!(saved[0].services, vec!["b".to_string()]);

        let repinned = state
            .add_git(AddProject {
                url: url.into(),
                r#ref: Some("v2".into()),
                name: None,
                services: Vec::new(),
            })
            .unwrap();
        assert!(matches!(&repinned.source, ProjectSource::Git { r#ref: Some(r), .. } if r == "v2"));
        assert_eq!(
            repinned.status,
            ProjectStatus::Cloning,
            "new ref queues a rebuild"
        );
        assert_eq!(state.list().len(), 1);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn another_spelling_of_a_registered_url_is_the_same_project() {
        let state = fake_state(FakeRemote::new(&[]));
        let existing = ready_git(&state, "https://github.com/a/b", None, "abc");
        for url in ["https://github.com/a/b.git", "https://GitHub.com/A/B/"] {
            let registered = state.register(git_spec(url, None, None)).unwrap();
            assert_eq!(registered.id, existing.id, "{url}");
            assert_eq!(registered.source, existing.source, "{url}");
        }
        assert_eq!(state.list().len(), 1);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn periodic_check_skips_projects_not_opted_in() {
        let remote = FakeRemote::new(&[("HEAD", "moved")]);
        let state = fake_state(Arc::clone(&remote));
        let off = ready_git(&state, "file:///nowhere/p/off", None, "abc");
        let on = ready_git(&state, "file:///nowhere/p/on", None, "abc");

        state.refresh_all().await;
        assert_eq!(remote.calls(), 0, "nothing is checked by default");
        assert!(
            state
                .list()
                .iter()
                .all(|p| p.status == ProjectStatus::Ready)
        );

        state
            .update(
                &on.id,
                UpdateProject {
                    auto_refresh: Some(true),
                },
            )
            .unwrap();
        state.refresh_all().await;
        assert_eq!(remote.calls(), 1);
        assert_eq!(state.get(&on.id).unwrap().status, ProjectStatus::Cloning);
        assert_eq!(state.get(&off.id).unwrap().status, ProjectStatus::Ready);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn periodic_check_retries_transient_failures() {
        let remote = FakeRemote::new(&[("HEAD", "abc")]);
        let state = fake_state(Arc::clone(&remote));
        let dns = ready_git(&state, "file:///nowhere/f/dns", None, "abc");
        let auth = ready_git(&state, "file:///nowhere/f/auth", None, "abc");
        state.set_status(
            &dns.id,
            ProjectStatus::Failed,
            Some("git fetch failed: fatal: unable to access 'https://github.com/a/b/': Could not resolve host: github.com".into()),
        );
        state.set_status(
            &auth.id,
            ProjectStatus::Failed,
            Some("git fetch failed: fatal: Authentication failed".into()),
        );

        state.refresh_all().await;
        assert_eq!(state.get(&dns.id).unwrap().status, ProjectStatus::Cloning);
        assert_eq!(state.get(&auth.id).unwrap().status, ProjectStatus::Failed);
        assert_eq!(remote.calls(), 0, "a retry needs no remote check");
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn remote_check_reindexes_only_when_the_commit_moved() {
        let remote = FakeRemote::new(&[("HEAD", "abc"), ("main", "m1")]);
        let state = fake_state(Arc::clone(&remote));
        let unpinned = ready_git(&state, "file:///nowhere/x/unpinned", None, "abc");
        let pinned = ready_git(&state, "file:///nowhere/x/pinned", Some("main"), "m1");

        assert_eq!(
            state.refresh_project(&unpinned.id).await.unwrap(),
            Refresh::Unchanged
        );
        assert_eq!(
            state.refresh_project(&pinned.id).await.unwrap(),
            Refresh::Unchanged
        );
        assert_eq!(remote.calls(), 2);
        assert!(
            state
                .list()
                .iter()
                .all(|p| p.status == ProjectStatus::Ready)
        );

        remote.set("main", "m2");
        assert_eq!(
            state.refresh_project(&pinned.id).await.unwrap(),
            Refresh::Reindexing
        );
        assert_eq!(
            state.get(&pinned.id).unwrap().status,
            ProjectStatus::Cloning
        );
        assert_eq!(
            state.refresh_project(&pinned.id).await.unwrap(),
            Refresh::Skipped,
            "a project being rebuilt is not checked again"
        );
        assert_eq!(
            state.get(&unpinned.id).unwrap().status,
            ProjectStatus::Ready
        );
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn seen_version_moves_an_unpinned_project_to_its_tag() {
        let remote = FakeRemote::new(&[
            ("HEAD", "abc"),
            ("v1.2.0", "t1"),
            ("2.0.0", "t2"),
            ("main", "abc"),
        ]);
        let state = fake_state(Arc::clone(&remote));
        let vee = ready_git(&state, "file:///nowhere/t/vee", None, "abc");
        let bare = ready_git(&state, "file:///nowhere/t/bare", None, "abc");
        let missing = ready_git(&state, "file:///nowhere/t/missing", None, "abc");
        let pinned = ready_git(&state, "file:///nowhere/t/pinned", Some("main"), "abc");
        for (p, v) in [
            (&vee, "1.2.0"),
            (&bare, "2.0.0"),
            (&missing, "9.9.9"),
            (&pinned, "1.2.0"),
        ] {
            state
                .write()
                .iter_mut()
                .find(|e| e.project.id == p.id)
                .unwrap()
                .project
                .seen_version = Some(v.into());
        }

        assert_eq!(
            state.refresh_project(&vee.id).await.unwrap(),
            Refresh::Reindexing
        );
        let vee = state.get(&vee.id).unwrap();
        assert_eq!(vee.tracked_ref.as_deref(), Some("v1.2.0"));
        assert_eq!(vee.status, ProjectStatus::Cloning);

        assert_eq!(
            state.refresh_project(&bare.id).await.unwrap(),
            Refresh::Reindexing
        );
        assert_eq!(
            state.get(&bare.id).unwrap().tracked_ref.as_deref(),
            Some("2.0.0")
        );

        assert_eq!(
            state.refresh_project(&missing.id).await.unwrap(),
            Refresh::Unchanged,
            "no tag for the version: keep following HEAD"
        );
        assert_eq!(state.get(&missing.id).unwrap().tracked_ref, None);

        assert_eq!(
            state.refresh_project(&pinned.id).await.unwrap(),
            Refresh::Unchanged
        );
        assert_eq!(
            state.get(&pinned.id).unwrap().tracked_ref,
            None,
            "a declared ref is never overridden"
        );

        let saved: Vec<Project> =
            serde_json::from_slice(&std::fs::read(state.data_dir.join("projects.json")).unwrap())
                .unwrap();
        assert_eq!(saved[0].seen_version.as_deref(), Some("1.2.0"));
        assert_eq!(saved[0].tracked_ref.as_deref(), Some("v1.2.0"));
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    /// Another task renames the project and saves, at once if the save slot is free, else later.
    fn rename_and_save(
        state: &AppState<crate::queries::GraphIndex>,
        id: &str,
        name: &str,
    ) -> Result<(), &'static str> {
        for entry in state.write().iter_mut().filter(|e| e.project.id == id) {
            entry.project.name = name.into();
        }
        drop(state.save_slot.try_lock().map_err(|_| "slot is held")?);
        state.save().unwrap();
        Ok(())
    }

    fn saved_projects(state: &AppState<crate::queries::GraphIndex>) -> Vec<Project> {
        serde_json::from_slice(&std::fs::read(state.registry_path()).unwrap()).unwrap()
    }

    #[test]
    fn a_save_never_overwrites_a_newer_one() {
        let state = fake_state(FakeRemote::new(&[]));
        let id = ready_git(&state, "file:///nowhere/s/ave", None, "abc").id;

        for overlap_in_write in [false, true] {
            let name = format!("newer-{overlap_in_write}");
            let mut other = Ok(());
            let mut other_in_write = Ok(());
            state
                .save_with(
                    || {
                        let snapshot = state.list();
                        if !overlap_in_write {
                            other = rename_and_save(&state, &id, &name);
                        }
                        snapshot
                    },
                    |projects| {
                        if overlap_in_write {
                            other_in_write = rename_and_save(&state, &id, &name);
                        }
                        write_atomic(&state.registry_path(), &serde_json::to_vec(projects)?)?;
                        Ok(())
                    },
                )
                .unwrap();
            if other.is_err() || other_in_write.is_err() {
                state.save().unwrap();
            }
            assert_eq!(saved_projects(&state)[0].name, name);
        }
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[test]
    fn corrupt_registry_is_moved_aside_and_the_server_starts_empty() {
        let state = fake_state(FakeRemote::new(&[]));
        std::fs::create_dir_all(&state.data_dir).unwrap();
        let path = state.registry_path();
        let contents: [&[u8]; 3] = [b"[{\"id\":", b"", b"\xff\xfe"];
        for bytes in contents {
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(state.restore().unwrap(), 0);
            assert!(state.list().is_empty());
            assert!(!path.exists());
        }
        let aside = |suffix: &str| {
            std::fs::read(
                state
                    .data_dir
                    .join(format!("projects.json.corrupt-1800000000{suffix}")),
            )
            .unwrap()
        };
        assert_eq!(aside(""), contents[0], "the first one is kept");
        assert_eq!(aside("-2"), contents[1]);
        assert_eq!(aside("-3"), contents[2]);

        ready_git(&state, "file:///nowhere/c/orrupt", None, "abc");
        assert_eq!(saved_projects(&state).len(), 1);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn alternating_versions_settle_on_the_newest() {
        let state = fake_state(FakeRemote::new(&[]));
        let p = ready_git(&state, "file:///nowhere/v/alt", None, "abc");
        assert_eq!(state.observe_version(&p.id, "0.31.0", 0), Some(true));
        let mut refreshes = 0;
        for i in 0..200u64 {
            let version = if i % 2 == 0 {
                "0.31.0"
            } else {
                "0.32.0-beta.2"
            };
            if state.observe_version(&p.id, version, 1_000 + i * 30) == Some(true) {
                refreshes += 1;
            }
        }
        assert_eq!(refreshes, 1);
        let got = state.get(&p.id).unwrap();
        assert_eq!(got.seen_version.as_deref(), Some("0.32.0-beta.2"));
        assert_eq!(got.recent_versions.len(), 2);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn a_flood_of_versions_is_bounded_and_checked_once() {
        let remote = FakeRemote::new(&[("HEAD", "abc")]);
        let state = fake_state(Arc::clone(&remote));
        let p = ready_git(&state, "file:///nowhere/v/flood", None, "abc");
        let saved_before = std::fs::read(state.registry_path()).unwrap();

        let slot = state.refresh_slot.lock().await;
        for n in 0..1_000 {
            state.note_version(&p.id, &format!("1.0.{n}"));
        }
        tokio::task::yield_now().await;
        let got = state.get(&p.id).unwrap();
        assert_eq!(got.recent_versions.len(), VERSIONS_KEPT);
        assert_eq!(got.seen_version.as_deref(), Some("1.0.999"));
        assert_eq!(
            std::fs::read(state.registry_path()).unwrap(),
            saved_before,
            "nothing is written on the ingest path"
        );
        drop(slot);
        let _ = state.refresh_slot.lock().await;
        assert_eq!(remote.calls(), 3, "one check: v1.0.999, 1.0.999 and HEAD");

        state.flush();
        assert_eq!(
            saved_projects(&state)[0].recent_versions.len(),
            VERSIONS_KEPT
        );
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn the_versions_kept_are_the_last_seen() {
        let state = fake_state(FakeRemote::new(&[]));
        let p = ready_git(&state, "file:///nowhere/v/kept", None, "abc");
        for n in 0..VERSIONS_KEPT as u64 {
            state.observe_version(&p.id, &format!("1.{n}.0"), 1_000 + n);
        }
        state.observe_version(&p.id, "1.0.0", 1_100);
        state.observe_version(&p.id, "0.9.0", 1_101);
        let kept: Vec<String> = state
            .get(&p.id)
            .unwrap()
            .recent_versions
            .into_iter()
            .map(|v| v.version)
            .collect();
        assert_eq!(kept.len(), VERSIONS_KEPT);
        assert!(kept.contains(&"1.0.0".into()), "seen again: {kept:?}");
        assert!(!kept.contains(&"1.1.0".into()), "the oldest: {kept:?}");
        assert!(kept.contains(&"0.9.0".into()), "the current one: {kept:?}");
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn implausible_versions_are_ignored() {
        let state = fake_state(FakeRemote::new(&[]));
        let p = ready_git(&state, "file:///nowhere/v/odd", None, "abc");
        let long = format!("1.0.0-{}", "x".repeat(VERSION_MAX_BYTES));
        for version in ["", "latest", "9f2c1ab", "1.2.3.4", &long] {
            assert_eq!(state.observe_version(&p.id, version, 10), None, "{version}");
        }
        assert!(state.get(&p.id).unwrap().recent_versions.is_empty());
        for version in ["v1.2.3", "1.2.3-beta.1", "1.2.4+build.5", "2"] {
            assert!(
                state.observe_version(&p.id, version, 10).is_some(),
                "{version}"
            );
        }
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn a_newer_version_that_stops_being_seen_ages_out() {
        let state = fake_state(FakeRemote::new(&[]));
        let p = ready_git(&state, "file:///nowhere/v/rollback", None, "abc");
        assert_eq!(state.observe_version(&p.id, "1.1.0", 0), Some(true));
        assert_eq!(state.observe_version(&p.id, "1.0.0", 10), Some(false));
        assert_eq!(state.observe_version(&p.id, "1.0.0", 20), None);
        assert_eq!(
            state.observe_version(&p.id, "1.0.0", VERSION_TTL_SECS + 5),
            Some(true),
            "rollback followed once 1.1.0 aged out"
        );
        let got = state.get(&p.id).unwrap();
        assert_eq!(got.seen_version.as_deref(), Some("1.0.0"));
        assert_eq!(got.recent_versions.len(), 1);
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[tokio::test]
    async fn a_saved_seen_version_counts_as_recent() {
        let state = fake_state(FakeRemote::new(&[]));
        let p = ready_git(&state, "file:///nowhere/v/legacy", None, "abc");
        state
            .write()
            .iter_mut()
            .find(|e| e.project.id == p.id)
            .unwrap()
            .project
            .seen_version = Some("0.32.0-beta.2".into());
        assert_eq!(state.observe_version(&p.id, "0.31.0", 100), Some(false));
        assert_eq!(
            state.get(&p.id).unwrap().seen_version.as_deref(),
            Some("0.32.0-beta.2")
        );
        let _ = std::fs::remove_dir_all(&state.data_dir);
    }

    #[test]
    fn projects_saved_without_recent_versions_still_load() {
        let json = r#"[{"id":"a","name":"a","source":{"kind":"git","url":"https://x/a","ref":null},
            "status":"ready","error":null,"commit":null,"indexed_at":null,"nodes":0,"edges":0,
            "services":[],"seen_version":"1.0.0"}]"#;
        let projects: Vec<Project> = serde_json::from_str(json).unwrap();
        assert!(projects[0].recent_versions.is_empty());
        assert!(
            !serde_json::to_string(&projects[0])
                .unwrap()
                .contains("recent_versions")
        );
    }

    #[test]
    fn semver_precedence() {
        use std::cmp::Ordering::*;
        for (a, b, want) in [
            ("0.32.0-beta.2", "0.31.0", Greater),
            ("0.32.0-beta.2", "0.32.0", Less),
            ("v1.2.0", "1.2.0", Equal),
            ("1.10.0", "1.9.0", Greater),
            ("1.0.0-alpha", "1.0.0-alpha.1", Less),
            ("1.0.0-beta.2", "1.0.0-beta.11", Less),
            ("1.0.0-alpha.beta", "1.0.0-alpha.1", Greater),
            ("1.0.0+build.5", "1.0.0", Equal),
            ("abc1234", "0.0.1", Less),
        ] {
            assert_eq!(compare_versions(a, b), want, "{a} vs {b}");
        }
    }

    #[test]
    fn version_tag_candidates() {
        assert_eq!(version_tags("1.2.0"), vec!["v1.2.0", "1.2.0"]);
        assert_eq!(
            version_tags("v0.29.0-beta.1"),
            vec!["v0.29.0-beta.1", "0.29.0-beta.1"]
        );
        assert!(version_tags("--bad").is_empty());
    }

    #[test]
    fn url_or_path() {
        assert!(is_url("https://github.com/a/b"));
        assert!(is_url("git@github.com:a/b"));
        assert!(!is_url("./src"));
        assert!(!is_url("/tmp/repo"));
        assert_eq!(path_slug(Path::new("/tmp/My Repo")), "my-repo");
    }
}
