//! What the routers of every domain share: the project a request targets and error answers.

use std::sync::Arc;

use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Json, Response};

use crate::error::{AppError, ErrorKind};
use crate::projects::AppState;
use crate::queries::GraphQueries;
use crate::server::ProjectState;

/// The project a request addresses: `{project}` in the path, else the first registered one.
pub struct Proj<Q: GraphQueries>(pub Arc<ProjectState<Q>>);

impl<Q: GraphQueries> FromRequestParts<Arc<AppState<Q>>> for Proj<Q> {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState<Q>>,
    ) -> Result<Self, AppError> {
        let params = RawPathParams::from_request_parts(parts, state)
            .await
            .map_err(|e| AppError::bad_request(e.to_string()))?;
        let id = params
            .iter()
            .find(|(k, _)| *k == "project")
            .map(|(_, v)| v.to_string());
        state.project_state(id.as_deref()).map(Proj)
    }
}

pub fn path_param(params: &RawPathParams, name: &str) -> Result<String, AppError> {
    params
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
        .ok_or_else(|| AppError::bad_request(format!("missing {name}")))
}

/// JSON error body `{ "error": ..., "status"?: project status }`.
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({ "error": self.message });
        let status = match self.kind {
            ErrorKind::NotFound => StatusCode::NOT_FOUND,
            ErrorKind::BadRequest => StatusCode::BAD_REQUEST,
            ErrorKind::Forbidden => StatusCode::FORBIDDEN,
            ErrorKind::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            ErrorKind::NotReady(status) => {
                body["status"] = serde_json::to_value(status).unwrap_or_default();
                StatusCode::CONFLICT
            }
            ErrorKind::Gone => StatusCode::GONE,
            ErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(body)).into_response()
    }
}
