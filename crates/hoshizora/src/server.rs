//! HTTP API from `docs/api.md`, the OTLP/HTTP receiver and the embedded viewer.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, RawPathParams, Request, State};
use axum::http::{HeaderMap, Method, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use futures::Stream;
use hoshizora_model::api::{Insights, NodeDetail, Project, Source, StatesReport};
use hoshizora_model::clock::Clock;
use hoshizora_model::{EdgeKind, Graph, Insight, LiveEvent, Node, NodeStats, RuntimeSpan};
use hoshizora_runtime::route::{ProjectCandidate, project_for_span};
use hoshizora_runtime::{NodeLookup, Runtime, RuntimeConfig, StatsSnapshot, Trace, otlp};
use serde::Deserialize;
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

use crate::assets;
use crate::error::{AppError, bad_request, not_found};
use crate::http::{Proj, path_param};
use crate::projects::{AppState, stats_path};
use crate::queries::{GraphQueries, parse_edge_kinds, parse_effect_kind};
use hoshizora_core::InsightOptions;

/// One ready project: its graph, runtime and live event stream.
pub struct ProjectState<Q: GraphQueries> {
    pub queries: Arc<Q>,
    pub runtime: Mutex<Runtime<Arc<Q>>>,
    pub events: broadcast::Sender<LiveEvent>,
    pub root: PathBuf,
    /// `/api/graph` bodies, serialised once: the graph is immutable until a reindex replaces
    /// the whole `ProjectState`.
    graph_json: Bytes,
    slim_graph_json: Bytes,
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

    fn now(&self) -> u64 {
        self.clock.now_unix_nanos()
    }

    fn runtime(&self) -> std::sync::MutexGuard<'_, Runtime<Arc<Q>>> {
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

/// Settings the viewer reads from `GET /api/config`.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct UiConfig {
    pub feedback_endpoint: Option<String>,
}

#[cfg(test)]
pub fn router<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>) -> Router {
    router_with(state, UiConfig::default())
}

pub fn router_with<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>, ui: UiConfig) -> Router {
    let api = project_routes::<Q>("/api")
        .merge(project_routes::<Q>("/api/projects/{project}"))
        .merge(crate::projects::router::routes::<Q>())
        .layer(CompressionLayer::new());
    Router::new()
        .merge(api)
        .route("/healthz", get(healthz))
        .route("/version", get(version))
        .route("/api/config", get(move || async move { Json(ui) }))
        .route("/api/runtime/stream", get(stream::<Q>))
        .route("/api/projects/{project}/runtime/stream", get(stream::<Q>))
        .fallback(static_assets)
        .layer(middleware::from_fn(refuse_cross_site_writes))
        .merge(otlp_routes::<Q>())
        .with_state(state)
}

/// The OTLP port is reachable by every span sender, so it must never serve the API.
pub fn otlp_router<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>) -> Router {
    otlp_routes::<Q>().with_state(state)
}

fn otlp_routes<Q: GraphQueries + 'static>() -> Router<Arc<AppState<Q>>> {
    Router::new()
        .route(
            "/v1/traces",
            post(traces_ingest::<Q>).layer(DefaultBodyLimit::max(OTLP_MAX_BODY_BYTES)),
        )
        .layer(span_cors())
}

/// Compressed (wire) size; `otlp::MAX_DECODED_BYTES` bounds what a gzip body may inflate to.
const OTLP_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Every graph/query/runtime route under `prefix`, resolved against that project's graph.
fn project_routes<Q: GraphQueries + 'static>(prefix: &str) -> Router<Arc<AppState<Q>>> {
    let p = |s: &str| format!("{prefix}{s}");
    Router::new()
        .route(&p("/graph"), get(graph::<Q>))
        .route(&p("/nodes/{*id}"), get(node_detail::<Q>))
        .route(&p("/source"), get(source::<Q>))
        .route(&p("/search"), get(search::<Q>))
        .route(&p("/entrypoints"), get(entrypoints::<Q>))
        .route(&p("/flow"), get(flow::<Q>))
        .route(&p("/impact"), get(impact::<Q>))
        .route(&p("/story"), get(story::<Q>))
        .route(&p("/dead"), get(dead::<Q>))
        .route(&p("/effects"), get(effects::<Q>))
        .route(&p("/insights"), get(insights::<Q>))
        .route(&p("/states"), get(states::<Q>))
        .route(&p("/runtime/stats"), get(runtime_stats::<Q>))
        .route(&p("/runtime/traces"), get(runtime_traces::<Q>))
        .route(&p("/runtime/traces/{trace_id}"), get(runtime_trace::<Q>))
}

async fn healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }))
}

/// Lets web pages of any origin export spans. Browser OTel exporters send credentials, which a
/// wildcard origin would make the browser reject. Only for the span route, whose answers carry
/// no data: on `/api` it would let any site read private source with the visitor's credentials.
fn span_cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::mirror_request())
        .allow_credentials(true)
        .allow_headers(AllowHeaders::mirror_request())
        .allow_methods([Method::POST])
        .max_age(Duration::from_secs(3600))
}

/// A page of another origin can send a body-less POST such as `/api/purge` without a CORS
/// preflight, with the visitor's client certificate. Clients that are not browsers send neither
/// header and pass.
async fn refuse_cross_site_writes(req: Request, next: Next) -> Response {
    if !req.method().is_safe() && is_cross_site(req.headers()) {
        return AppError::forbidden("cross-site requests may not change anything").into_response();
    }
    next.run(req).await
}

fn is_cross_site(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        return site != "same-origin" && site != "none";
    }
    let Some(origin) = headers.get(header::ORIGIN) else {
        return false;
    };
    let origin_host = origin
        .to_str()
        .ok()
        .and_then(|o| o.split_once("://"))
        .map(|(_, host)| host);
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    origin_host.is_none() || origin_host != host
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

#[derive(Deserialize)]
struct GraphParams {
    detail: Option<String>,
}

async fn graph<Q: GraphQueries>(Proj(state): Proj<Q>, Query(p): Query<GraphParams>) -> Response {
    let body = match p.detail.as_deref() {
        Some("slim") => state.slim_graph_json.clone(),
        _ => state.graph_json.clone(),
    };
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// Same `Graph` shape with the fields the 3D view never reads stripped: docs, signatures,
/// direct effects, edge attrs (except `candidates`) and structural `contains`/`imports`/`uses`
/// edges, which the viewer rebuilds from `Node.parent`.
pub fn slim_graph(graph: &Graph) -> Graph {
    let nodes = graph
        .nodes
        .iter()
        .map(|n| {
            let mut n = n.clone();
            if let Some(f) = n.function.as_mut() {
                f.doc = None;
                f.signature = String::new();
                f.params = Vec::new();
                f.attributes = Vec::new();
                f.complexity.basis = Vec::new();
            }
            n
        })
        .collect();
    let edges = graph
        .edges
        .iter()
        .filter(|e| {
            !matches!(
                e.kind,
                EdgeKind::Contains | EdgeKind::Imports | EdgeKind::Uses
            )
        })
        .map(|e| {
            let mut e = e.clone();
            e.attrs.retain(|k, _| k == "candidates");
            e
        })
        .collect();
    Graph {
        meta: graph.meta.clone(),
        nodes,
        edges,
        states: hoshizora_model::States::default(),
        unresolved: Vec::new(),
    }
}

async fn node_detail<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    params: RawPathParams,
) -> Result<Json<NodeDetail>, AppError> {
    let id = decode_id(&path_param(&params, "id")?);
    let node = state
        .queries
        .node(&id)
        .ok_or_else(|| not_found("node"))?
        .clone();
    let source = match (&node.file, node.span) {
        (Some(file), Some(span)) => {
            let (root, file) = (state.root.clone(), file.clone());
            tokio::task::spawn_blocking(move || {
                read_source(&root, &file, span.start_line, span.end_line).ok()
            })
            .await
            .ok()
            .flatten()
        }
        _ => None,
    };
    let stats = state.runtime().node_stats(&id, state.now());
    Ok(Json(NodeDetail {
        incoming: state.queries.incoming(&id),
        outgoing: state.queries.outgoing(&id),
        node,
        source,
        stats,
    }))
}

fn decode_id(raw: &str) -> String {
    if raw.contains('%') {
        percent_encoding::percent_decode_str(raw)
            .decode_utf8_lossy()
            .into_owned()
    } else {
        raw.to_string()
    }
}

#[derive(Deserialize)]
struct SourceParams {
    file: String,
    start: Option<u32>,
    end: Option<u32>,
}

async fn source<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<SourceParams>,
) -> Result<Json<Source>, AppError> {
    let start = p.start.unwrap_or(1).max(1);
    let end = p.end.unwrap_or(u32::MAX).max(start);
    if !state.root.exists() {
        return Err(AppError::gone(SOURCE_UNAVAILABLE));
    }
    let root = state.root.clone();
    tokio::task::spawn_blocking(move || read_source(&root, &p.file, start, end))
        .await
        .map_err(|_| AppError::internal("source read failed"))?
        .map(Json)
}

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

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    limit: Option<usize>,
}

async fn search<Q: GraphQueries>(Proj(state): Proj<Q>, Query(p): Query<SearchParams>) -> Response {
    Json(state.queries.search(&p.q, p.limit.unwrap_or(20))).into_response()
}

async fn entrypoints<Q: GraphQueries>(Proj(state): Proj<Q>) -> Json<Vec<Node>> {
    Json(state.queries.entrypoints())
}

#[derive(Deserialize)]
struct FlowParams {
    from: String,
    depth: Option<u32>,
    kinds: Option<String>,
}

pub const DEFAULT_DEPTH: u32 = 8;

async fn flow<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<FlowParams>,
) -> Result<Response, AppError> {
    let kinds = parse_edge_kinds(p.kinds.as_deref().unwrap_or_default())
        .map_err(|e| bad_request(e.to_string()))?;
    state
        .queries
        .flow(&p.from, p.depth.unwrap_or(DEFAULT_DEPTH), &kinds)
        .map(|s| Json(s).into_response())
        .ok_or_else(|| not_found("node"))
}

#[derive(Deserialize)]
struct ImpactParams {
    of: String,
    depth: Option<u32>,
}

async fn impact<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<ImpactParams>,
) -> Result<Response, AppError> {
    state
        .queries
        .impact(&p.of, p.depth.unwrap_or(DEFAULT_DEPTH))
        .map(|s| Json(s).into_response())
        .ok_or_else(|| not_found("node"))
}

#[derive(Deserialize)]
struct StoryParams {
    from: String,
    depth: Option<u32>,
}

async fn story<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<StoryParams>,
) -> Result<Response, AppError> {
    state
        .queries
        .story(&p.from, p.depth.unwrap_or(DEFAULT_DEPTH))
        .map(|s| Json(s).into_response())
        .ok_or_else(|| not_found("node"))
}

async fn dead<Q: GraphQueries>(Proj(state): Proj<Q>) -> Json<Vec<Node>> {
    Json(state.queries.dead())
}

#[derive(Deserialize)]
struct EffectsParams {
    kind: String,
    target: Option<String>,
}

async fn effects<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<EffectsParams>,
) -> Result<Json<Vec<Node>>, AppError> {
    let kind = parse_effect_kind(&p.kind).map_err(|e| bad_request(e.to_string()))?;
    Ok(Json(state.queries.with_effect(kind, p.target.as_deref())))
}

#[derive(Deserialize)]
struct InsightsParams {
    #[serde(default)]
    include_tests: bool,
    #[serde(default)]
    unhandled_values: bool,
    #[serde(default)]
    inefficient: bool,
}

async fn insights<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<InsightsParams>,
) -> Json<Insights> {
    Json(Insights {
        insights: all_insights(
            &state,
            InsightOptions {
                include_tests: p.include_tests,
                unhandled_values: p.unhandled_values,
            },
            p.inefficient,
        ),
    })
}

#[derive(Deserialize)]
struct StatesParams {
    domain: Option<String>,
}

async fn states<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<StatesParams>,
) -> Json<StatesReport> {
    Json(state.queries.states(p.domain.as_deref()))
}

pub fn all_insights<Q: GraphQueries>(
    state: &ProjectState<Q>,
    opts: InsightOptions,
    inefficient: bool,
) -> Vec<Insight> {
    let statics = crate::queries::shown(state.queries.static_insights(opts), inefficient);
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

#[derive(Deserialize)]
struct IngestParams {
    project: Option<String>,
}

async fn traces_ingest<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
    Query(q): Query<IngestParams>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or(otlp::CONTENT_TYPE_PROTOBUF)
        .to_string();
    let encoding = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok());
    let spans = match otlp::decode(&content_type, encoding, &body) {
        Ok(spans) => spans,
        Err(e) => {
            tracing::warn!(error = %e, "rejected OTLP export");
            if e.is::<otlp::BodyTooLarge>() {
                return AppError::payload_too_large(e).into_response();
            }
            return AppError::bad_request(e).into_response();
        }
    };
    let hint = headers
        .get("x-hoshizora-project")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or(q.project);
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
        match project_for_span(&span, hint.as_deref(), &candidates) {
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
            not_ready.push(id.as_str());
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
        return AppError::not_found(&e.to_string()).into_response();
    }
    if unplaced > 0 {
        tracing::debug!(spans = unplaced, "dropped spans no project claims");
    }
    tracing::debug!(spans = count, "ingested OTLP export");
    let reason = format!("project not ready: {}", not_ready.join(", "));
    let (mime, body) = otlp::response(&content_type, rejected, &reason);
    ([(header::CONTENT_TYPE, mime)], body).into_response()
}

async fn runtime_stats<Q: GraphQueries>(Proj(state): Proj<Q>) -> Json<Vec<NodeStats>> {
    Json(state.runtime().stats(state.now()))
}

#[derive(Deserialize)]
struct TracesParams {
    limit: Option<usize>,
}

async fn runtime_traces<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    Query(p): Query<TracesParams>,
) -> Json<Vec<Trace>> {
    Json(state.runtime().traces(p.limit.unwrap_or(50)))
}

async fn runtime_trace<Q: GraphQueries>(
    Proj(state): Proj<Q>,
    params: RawPathParams,
) -> Result<Json<Trace>, AppError> {
    let trace_id = path_param(&params, "trace_id")?;
    state
        .runtime()
        .trace(&trace_id)
        .map(Json)
        .ok_or_else(|| not_found("trace"))
}

async fn stream<Q: GraphQueries>(
    Proj(state): Proj<Q>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|item| match item {
        Ok(event) => match serde_json::to_string(&event) {
            Ok(json) => Some(Ok(Event::default().data(json))),
            Err(_) => None,
        },
        Err(_lagged) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn static_assets(uri: Uri) -> Response {
    assets::serve(uri.path())
}

/// `effects by kind` summary used by `hoshizora index`.
pub fn effects_by_kind(nodes: &[Node]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for e in nodes.iter().flat_map(|n| &n.effects.direct) {
        let key = serde_json::to_value(e.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{:?}", e.kind));
        *out.entry(key).or_insert(0) += 1;
    }
    out
}

#[cfg(test)]
mod tests;
