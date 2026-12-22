//! The runtime side of a project: its span store, live events and saved stats, and the routing
//! of an export to the projects its spans belong to.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use hoshizora_core::InsightOptions;
use hoshizora_model::api::Project;
use hoshizora_model::clock::Clock;
use hoshizora_model::{Insight, LiveEvent, RuntimeSpan};
use hoshizora_runtime::route::{ProjectCandidate, project_for_span};
use hoshizora_runtime::{Runtime, RuntimeConfig, StatsSnapshot};
use tokio::sync::broadcast;

use crate::error::AppError;
use crate::graph::{GraphQueries, slim_graph};
use crate::projects::{AppState, stats_path};

/// One ready project: its graph, runtime and live event stream.
pub struct ProjectState<Q: GraphQueries> {
    pub queries: Arc<Q>,
    pub runtime: Mutex<Runtime<Arc<Q>>>,
    pub events: broadcast::Sender<LiveEvent>,
    pub root: PathBuf,
    /// `/api/graph` bodies, serialised once: the graph is immutable until a reindex replaces
    /// the whole `ProjectState`.
    pub graph_json: Bytes,
    pub slim_graph_json: Bytes,
    stats_restored: AtomicBool,
    /// Held while the stats file is written; false once the project is removed.
    persisting: Mutex<bool>,
    clock: Arc<dyn Clock>,
}

impl<Q: GraphQueries + 'static> ProjectState<Q> {
    pub fn new(
        queries: Q,
        root: PathBuf,
        config: RuntimeConfig,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        let queries = Arc::new(queries);
        let runtime = Runtime::new(config, Arc::clone(&queries));
        let (events, _) = broadcast::channel(4096);
        let graph_json = Bytes::from(serde_json::to_vec(queries.graph()).unwrap_or_default());
        let slim_graph_json =
            Bytes::from(serde_json::to_vec(&slim_graph(queries.graph())).unwrap_or_default());
        Arc::new(Self {
            queries,
            runtime: Mutex::new(runtime),
            events,
            root,
            graph_json,
            slim_graph_json,
            stats_restored: AtomicBool::new(false),
            persisting: Mutex::new(true),
            clock,
        })
    }

    pub fn now(&self) -> u64 {
        self.clock.now_unix_nanos()
    }

    pub fn runtime(&self) -> std::sync::MutexGuard<'_, Runtime<Arc<Q>>> {
        self.runtime.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Broadcasts stats for nodes that changed since the previous tick.
    pub fn publish_stats(&self) {
        let now = self.now();
        let changed = self.runtime().take_changed(now);
        if !changed.is_empty() {
            let _ = self.events.send(LiveEvent::Stats { stats: changed });
        }
    }

    /// Merges the aggregates saved at `path` into the runtime, once per `ProjectState`.
    pub fn restore_stats(&self, path: &Path) {
        if self.stats_restored.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(snapshot) = StatsSnapshot::load(path) {
            let added = self.runtime().import_stats(&snapshot);
            tracing::info!(path = %path.display(), nodes = added, "restored runtime stats");
        }
    }

    /// Makes every later [`Self::persist_stats`] do nothing: the ticker and a rebuild may still
    /// hold this state after its project was removed, or its id registered again.
    pub fn stop_persisting(&self) {
        *self.persisting.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }

    /// Writes the aggregates to `path`; nothing is written while there are none.
    pub fn persist_stats(&self, path: &Path) {
        let persisting = self.persisting.lock().unwrap_or_else(|e| e.into_inner());
        if !*persisting {
            return;
        }
        let snapshot = self.runtime().export_stats(self.now());
        if snapshot.nodes.is_empty() {
            return;
        }
        if let Err(e) = snapshot.save(path) {
            tracing::warn!(path = %path.display(), error = %e, "saving runtime stats");
        }
    }

    fn stats_persist_secs(&self) -> u64 {
        self.runtime().config().stats_persist_secs.max(1)
    }
}

/// Saves every ready project's aggregates.
pub fn persist_all_stats<Q: GraphQueries + 'static>(state: &AppState<Q>) {
    for (id, _, project) in state.candidates() {
        project.persist_stats(&stats_path(&state.data_dir, &id));
    }
}

/// Every second while the server runs: restores saved aggregates into projects that have not
/// loaded them yet, emits a `Stats` live event per project, and periodically saves aggregates.
pub fn spawn_stats_ticker<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let mut ticks: u64 = 0;
        loop {
            tick.tick().await;
            ticks += 1;
            for (id, _, project) in state.candidates() {
                let path = stats_path(&state.data_dir, &id);
                project.restore_stats(&path);
                project.publish_stats();
                if ticks.is_multiple_of(project.stats_persist_secs()) {
                    project.persist_stats(&path);
                }
            }
        }
    });
}

pub fn all_insights<Q: GraphQueries>(
    state: &ProjectState<Q>,
    opts: InsightOptions,
    inefficient: bool,
) -> Vec<Insight> {
    let statics = crate::graph::shown(state.queries.static_insights(opts), inefficient);
    state.runtime().insights(state.now(), &statics)
}

struct Candidate<Q: GraphQueries> {
    project: Project,
    /// `None` while the project is not ready.
    state: Option<Arc<ProjectState<Q>>>,
}

impl<Q: GraphQueries> ProjectCandidate for Candidate<Q> {
    fn id(&self) -> &str {
        &self.project.id
    }
    fn name(&self) -> &str {
        &self.project.name
    }
    fn services(&self) -> &[String] {
        &self.project.services
    }
    fn locates(&self, span: &RuntimeSpan) -> bool {
        self.state
            .as_ref()
            .is_some_and(|s| s.runtime().locates(span))
    }
}

/// What became of an export: spans of projects that are not ready are rejected.
pub struct Ingested {
    pub rejected: usize,
    pub not_ready: Vec<String>,
}

/// Stores each span in the project it belongs to. `hint` names a project by id or name; an
/// unknown one is an error once the spans that need no hint are stored.
pub fn ingest<Q: GraphQueries>(
    state: &Arc<AppState<Q>>,
    spans: Vec<RuntimeSpan>,
    hint: Option<&str>,
) -> Result<Ingested, AppError> {
    let candidates: Vec<Candidate<Q>> = state
        .span_targets()
        .into_iter()
        .map(|(project, state)| Candidate { project, state })
        .collect();
    let count = spans.len();
    let mut per_project: Vec<Vec<RuntimeSpan>> = vec![Vec::new(); candidates.len()];
    let mut unplaced = 0usize;
    let mut unroutable = None;
    for span in spans {
        match project_for_span(&span, hint, &candidates) {
            Ok(Some(i)) => per_project[i].push(span),
            Ok(None) => unplaced += 1,
            Err(e) => unroutable = Some(e),
        }
    }
    let mut not_ready = Vec::new();
    let mut rejected = 0usize;
    for (candidate, spans) in candidates.iter().zip(per_project) {
        if spans.is_empty() {
            continue;
        }
        let id = &candidate.project.id;
        let Some(project) = &candidate.state else {
            if state.first_drop(id) {
                tracing::warn!(project = id, "dropping spans until the project is ready");
            }
            rejected += spans.len();
            not_ready.push(id.clone());
            continue;
        };
        if let Some(version) = spans.iter().find_map(|s| s.attrs.get("service.version")) {
            state.note_version(id, version);
        }
        let now = project.now();
        let events = project.runtime().ingest(spans, now);
        for event in events {
            let _ = project.events.send(event);
        }
    }
    if let Some(e) = unroutable {
        return Err(AppError::not_found(&e.to_string()));
    }
    if unplaced > 0 {
        tracing::debug!(spans = unplaced, "dropped spans no project claims");
    }
    tracing::debug!(spans = count, "ingested OTLP export");
    Ok(Ingested {
        rejected,
        not_ready,
    })
}
