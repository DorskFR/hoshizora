//! The viewer's `viewer/src/wire.ts`: TypeScript types of every body the HTTP API answers or reads.

use std::path::Path;

use hoshizora_model::api::{
    AddProject, Impact, Insights, NodeDetail, Project, PurgeReport, SearchHit, StatesReport,
    Storage, Story, Subgraph, UpdateProject,
};
use hoshizora_model::{Graph, LiveEvent};
use hoshizora_runtime::Trace;
use ts_rs::{Config, TS};

use crate::server::UiConfig;

const UPDATE: &str = "HOSHIZORA_UPDATE_WIRE";

// One test exports all crates' types: ts-rs truncates the file at the first write of each process.
#[test]
fn viewer_types_match_the_api() {
    let dir = std::env::temp_dir().join(format!("hoshizora-wire-{}", std::process::id()));
    let cfg = Config::new().with_out_dir(&dir).with_large_int("number");
    macro_rules! export {
        ($($ty:ty),* $(,)?) => { $(<$ty>::export_all(&cfg).unwrap();)* };
    }
    export!(
        AddProject,
        Graph,
        Impact,
        Insights,
        LiveEvent,
        NodeDetail,
        Project,
        PurgeReport,
        SearchHit,
        StatesReport,
        Storage,
        Story,
        Subgraph,
        Trace,
        UiConfig,
        UpdateProject,
    );
    let generated = std::fs::read_to_string(dir.join("wire.ts")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../viewer/src/wire.ts");
    if std::env::var_os(UPDATE).is_some() {
        std::fs::write(&path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(&path).unwrap_or_default();
    let stale = generated
        .lines()
        .zip(committed.lines().chain(std::iter::repeat("")))
        .find(|(new, old)| new != old);
    assert!(
        generated == committed,
        "viewer/src/wire.ts is stale, run `{UPDATE}=1 cargo test -p hoshizora viewer_types`\n\
         first difference (generated, committed): {stale:#?}"
    );
}
