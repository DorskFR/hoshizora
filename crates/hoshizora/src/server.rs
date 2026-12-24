//! Puts the domain routers together with the embedded viewer.

use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderMap, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use tower_http::compression::CompressionLayer;

use crate::error::AppError;
use crate::graph::GraphQueries;
use crate::projects::AppState;
use crate::{assets, graph, projects, runtime};

/// Settings the viewer reads from `GET /api/config`.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct UiConfig {
    pub feedback_endpoint: Option<String>,
}

#[cfg(test)]
pub fn router<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>) -> Router {
    router_with(state, UiConfig::default(), kagi_owner::off())
}

pub fn router_with<Q: GraphQueries + 'static>(
    state: Arc<AppState<Q>>,
    ui: UiConfig,
    passkeys: Router<Arc<AppState<Q>>>,
) -> Router {
    let project_routes = |prefix: &str| {
        graph::router::routes::<Q>(prefix).merge(runtime::router::routes::<Q>(prefix))
    };
    let api = project_routes("/api")
        .merge(project_routes("/api/projects/{project}"))
        .merge(projects::router::routes::<Q>())
        .layer(CompressionLayer::new());
    Router::new()
        .merge(api)
        .route("/healthz", get(healthz))
        .route("/version", get(version))
        .route("/api/config", get(move || async move { Json(ui) }))
        .merge(runtime::router::stream_routes::<Q>())
        .merge(passkeys)
        .fallback(static_assets)
        .layer(middleware::from_fn(refuse_cross_site_writes))
        .merge(runtime::router::otlp_routes::<Q>())
        .with_state(state)
}

/// The OTLP port is reachable by every span sender, so it must never serve the API.
pub fn otlp_router<Q: GraphQueries + 'static>(state: Arc<AppState<Q>>) -> Router {
    runtime::router::otlp_routes::<Q>().with_state(state)
}

async fn healthz() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn version() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }))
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

async fn static_assets(uri: Uri) -> Response {
    assets::serve(uri.path())
}

#[cfg(test)]
mod tests;
