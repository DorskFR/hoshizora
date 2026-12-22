//! What a service can refuse, free of HTTP: `http.rs` turns it into a status and a body.

use hoshizora_model::api::ProjectStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    NotFound,
    BadRequest,
    Forbidden,
    TooLarge,
    /// The project is cloning, indexing or failed.
    NotReady(ProjectStatus),
    Gone,
    Internal,
}

#[derive(Debug)]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
}

impl AppError {
    fn new(kind: ErrorKind, message: impl ToString) -> Self {
        Self {
            kind,
            message: message.to_string(),
        }
    }

    pub fn not_found(what: &str) -> Self {
        Self::new(ErrorKind::NotFound, format!("{what} not found"))
    }

    pub fn bad_request(msg: impl ToString) -> Self {
        Self::new(ErrorKind::BadRequest, msg)
    }

    pub fn forbidden(msg: impl ToString) -> Self {
        Self::new(ErrorKind::Forbidden, msg)
    }

    pub fn payload_too_large(msg: impl ToString) -> Self {
        Self::new(ErrorKind::TooLarge, msg)
    }

    pub fn not_ready(status: ProjectStatus, msg: &str) -> Self {
        Self::new(ErrorKind::NotReady(status), msg)
    }

    pub fn gone(msg: impl ToString) -> Self {
        Self::new(ErrorKind::Gone, msg)
    }

    pub fn internal(msg: impl ToString) -> Self {
        Self::new(ErrorKind::Internal, msg)
    }
}

pub fn not_found(what: &str) -> AppError {
    AppError::not_found(what)
}

pub fn bad_request(msg: impl ToString) -> AppError {
    AppError::bad_request(msg)
}
