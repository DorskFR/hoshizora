//! The OTLP/HTTP receiver, runtime stats, traces and the live stream.

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, RawPathParams, State};
use axum::http::{HeaderMap, Method, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use futures::Stream;
use hoshizora_model::NodeStats;
use hoshizora_runtime::{Trace, otlp};
use serde::Deserialize;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

use super::service;
use crate::error::{AppError, not_found};
use crate::graph::GraphQueries;
use crate::http::{Proj, path_param};
use crate::projects::AppState;

/// Stats and traces under `prefix`.
pub fn routes<Q: GraphQueries + 'static>(prefix: &str) -> Router<Arc<AppState<Q>>> {
    let p = |s: &str| format!("{prefix}{s}");
    Router::new()
        .route(&p("/runtime/stats"), get(runtime_stats::<Q>))
        .route(&p("/runtime/traces"), get(runtime_traces::<Q>))
        .route(&p("/runtime/traces/{trace_id}"), get(runtime_trace::<Q>))
}

/// The live streams, apart from [`routes`] because compression would buffer their events.
pub fn stream_routes<Q: GraphQueries + 'static>() -> Router<Arc<AppState<Q>>> {
    Router::new()
        .route("/api/runtime/stream", get(stream::<Q>))
        .route("/api/projects/{project}/runtime/stream", get(stream::<Q>))
}

pub fn otlp_routes<Q: GraphQueries + 'static>() -> Router<Arc<AppState<Q>>> {
    Router::new()
        .route(
            "/v1/traces",
            post(traces_ingest::<Q>).layer(DefaultBodyLimit::max(OTLP_MAX_BODY_BYTES)),
        )
        .layer(span_cors())
}

/// Compressed (wire) size; `otlp::MAX_DECODED_BYTES` bounds what a gzip body may inflate to.
pub const OTLP_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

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
    let ingested = match service::ingest(&state, spans, hint.as_deref()) {
        Ok(ingested) => ingested,
        Err(e) => return e.into_response(),
    };
    let reason = format!("project not ready: {}", ingested.not_ready.join(", "));
    let (mime, body) = otlp::response(&content_type, ingested.rejected, &reason);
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
