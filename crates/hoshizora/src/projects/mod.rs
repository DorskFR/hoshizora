//! Registered repositories: clone, index, follow, purge.

mod data;
mod resource;
pub mod router;
mod service;

pub use data::{parse_spec, path_slug};
pub use resource::{load_specs_file, stats_path};
pub use service::*;
