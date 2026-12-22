//! Graph, source and query routes, all read-only.

use std::sync::Arc;

use axum::Router;
use axum::extract::{Query, RawPathParams};
use axum::http::header;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use hoshizora_core::InsightOptions;
use hoshizora_model::Node;
use hoshizora_model::api::{Insights, NodeDetail, Source, StatesReport};
use serde::Deserialize;

use super::resource::{SOURCE_UNAVAILABLE, read_source};
use super::service::{DEFAULT_DEPTH, GraphQueries, parse_edge_kinds, parse_effect_kind};
use crate::error::{AppError, bad_request, not_found};
use crate::http::{Proj, path_param};
use crate::projects::AppState;
use crate::runtime::all_insights;

/// Every graph and query route under `prefix`, resolved against that project's graph.
pub fn routes<Q: GraphQueries + 'static>(prefix: &str) -> Router<Arc<AppState<Q>>> {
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
