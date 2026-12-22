//! `/api/projects`, `/api/purge` and `/api/storage`.

use std::sync::Arc;

use axum::Router;
use axum::extract::{RawPathParams, State};
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::{get, post};
use hoshizora_model::api::{AddProject, Project, PurgeReport, Purged, Storage, UpdateProject};

use super::AppState;
use crate::error::{AppError, not_found};
use crate::http::path_param;
use crate::queries::GraphQueries;

pub fn routes<Q: GraphQueries + 'static>() -> Router<Arc<AppState<Q>>> {
    Router::new()
        .route(
            "/api/projects",
            get(list_projects::<Q>).post(add_project::<Q>),
        )
        .route(
            "/api/projects/{project}",
            get(get_project::<Q>)
                .patch(update_project::<Q>)
                .delete(delete_project::<Q>),
        )
        .route(
            "/api/projects/{project}/reindex",
            post(reindex_project::<Q>),
        )
        .route("/api/projects/{project}/purge", post(purge_project::<Q>))
        .route("/api/purge", post(purge_all::<Q>))
        .route("/api/storage", get(storage::<Q>))
}

async fn list_projects<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
) -> Json<Vec<Project>> {
    Json(state.list())
}

async fn add_project<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
    Json(req): Json<AddProject>,
) -> Result<(StatusCode, Json<Project>), AppError> {
    state.add_git(req).map(|p| (StatusCode::ACCEPTED, Json(p)))
}

async fn get_project<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
    params: RawPathParams,
) -> Result<Json<Project>, AppError> {
    let id = path_param(&params, "project")?;
    state.get(&id).map(Json).ok_or_else(|| not_found("project"))
}

async fn update_project<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
    params: RawPathParams,
    Json(req): Json<UpdateProject>,
) -> Result<Json<Project>, AppError> {
    let id = path_param(&params, "project")?;
    state.update(&id, req).map(Json)
}

async fn delete_project<Q: GraphQueries + 'static>(
    State(state): State<Arc<AppState<Q>>>,
    params: RawPathParams,
) -> Result<StatusCode, AppError> {
    let id = path_param(&params, "project")?;
    tokio::task::spawn_blocking(move || state.remove(&id))
        .await
        .map_err(|e| AppError::internal(format!("delete task panicked: {e}")))?
        .map(|()| StatusCode::NO_CONTENT)
}

async fn reindex_project<Q: GraphQueries>(
    State(state): State<Arc<AppState<Q>>>,
    params: RawPathParams,
) -> Result<(StatusCode, Json<Project>), AppError> {
    let id = path_param(&params, "project")?;
    state.reindex(&id).map(|p| (StatusCode::ACCEPTED, Json(p)))
}

async fn purge_project<Q: GraphQueries + 'static>(
    State(state): State<Arc<AppState<Q>>>,
    params: RawPathParams,
) -> Result<Json<Purged>, AppError> {
    let id = path_param(&params, "project")?;
    tokio::task::spawn_blocking(move || state.purge(&id))
        .await
        .map_err(|e| AppError::internal(format!("purge task panicked: {e}")))?
        .map(Json)
}

async fn purge_all<Q: GraphQueries + 'static>(
    State(state): State<Arc<AppState<Q>>>,
) -> Result<Json<PurgeReport>, AppError> {
    tokio::task::spawn_blocking(move || state.purge_all())
        .await
        .map(Json)
        .map_err(|e| AppError::internal(format!("purge task panicked: {e}")))
}

async fn storage<Q: GraphQueries + 'static>(
    State(state): State<Arc<AppState<Q>>>,
) -> Result<Json<Storage>, AppError> {
    tokio::task::spawn_blocking(move || state.storage())
        .await
        .map(Json)
        .map_err(|e| AppError::internal(format!("storage task panicked: {e}")))
}
