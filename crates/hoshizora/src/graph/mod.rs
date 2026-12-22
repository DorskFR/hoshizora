//! One project's graph: queries on it and the source files behind it.

mod resource;
pub mod router;
mod service;

#[cfg(test)]
pub use resource::{MAX_SOURCE_BYTES, SOURCE_UNAVAILABLE};
pub use service::*;
