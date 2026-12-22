//! Spans in, stats, traces and live events out.

pub mod router;
mod service;

pub use service::{ProjectState, all_insights, persist_all_stats, spawn_stats_ticker};
