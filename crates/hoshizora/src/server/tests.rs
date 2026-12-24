use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use hoshizora_core::InsightOptions;
use hoshizora_model::api::{
    AddProject, DomainReport, Impact, Project, ProjectStatus, SearchHit, StatesReport, Story,
    Subgraph,
};
use hoshizora_model::clock::Clock;
use hoshizora_model::{
    Confidence, Edge, EdgeKind, EffectKind, Effects, Graph, Language, Node, NodeKind, Span,
    StateDomain,
};
use hoshizora_model::{Insight, LiveEvent, RuntimeSpan};
use hoshizora_runtime::{NodeLookup, RuntimeConfig, otlp};
use http_body_util::BodyExt;
use opentelemetry_proto::tonic::collector::trace::v1::{
    ExportTraceServiceRequest, ExportTraceServiceResponse,
};
use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
use opentelemetry_proto::tonic::resource::v1::Resource;
use opentelemetry_proto::tonic::trace::v1::{ResourceSpans, ScopeSpans, span};
use prost::Message;
use tower::ServiceExt;

use super::*;
use crate::error::ErrorKind;
use crate::graph::{MAX_SOURCE_BYTES, SOURCE_UNAVAILABLE};
use crate::projects::stats_path;
use crate::runtime::router::OTLP_MAX_BODY_BYTES;
use crate::runtime::{ProjectState, persist_all_stats};

const FN_ID: &str = "fn:src/lib.rs#Store::create";

fn node(id: &str, kind: NodeKind, file: Option<&str>, span: Option<(u32, u32)>) -> Node {
    let rest = id.split_once(':').map_or(id, |(_, r)| r);
    let qualified = rest.split_once('#').map_or(rest, |(_, q)| q);
    Node {
        id: id.into(),
        kind,
        name: qualified.rsplit("::").next().unwrap_or(qualified).into(),
        qualified_name: qualified.into(),
        language: None,
        file: file.map(str::to_string),
        span: span.map(|(s, e)| Span {
            start_line: s,
            end_line: e,
        }),
        parent: None,
        function: None,
        effects: Effects::default(),
        entrypoint: None,
        dead: false,
        lines: 0,
    }
}

struct Fake {
    graph: Graph,
}

impl Fake {
    fn new() -> Self {
        let mut graph = Graph::default();
        graph.meta.root = "/tmp/fake".into();
        graph.meta.indexer = hoshizora_core::INDEXER_VERSION.into();
        let mut function = node(FN_ID, NodeKind::Function, Some("src/lib.rs"), Some((2, 3)));
        function.function = Some(hoshizora_model::FunctionInfo {
            signature: "fn create(&self) -> Session".into(),
            params: vec![hoshizora_model::Param {
                name: "self".into(),
                ty: None,
                default: None,
            }],
            returns: Some("Session".into()),
            doc: Some("Creates a session.".into()),
            is_async: true,
            is_method: true,
            visibility: hoshizora_model::Visibility::Public,
            attributes: vec!["instrument".into()],
            cyclomatic: 2,
            branches: 1,
            loops: 1,
            max_loop_depth: 1,
            pairwise: false,
            recursive: false,
            complexity: hoshizora_model::Complexity {
                time: "O(n)".into(),
                space: "O(1)".into(),
                basis: vec!["one loop".into()],
            },
            fan_in: 1,
            fan_out: 0,
            flows: vec![],
        });
        function.effects = Effects {
            direct: vec![hoshizora_model::Effect {
                kind: EffectKind::DbRead,
                target: Some("sessions".into()),
                via: "sqlx::query".into(),
                line: 3,
                loop_depth: 1,
                awaited: true,
                rule: "rust.sqlx.query".into(),
            }],
            transitive: vec![EffectKind::DbRead],
        };
        graph.nodes = vec![
            function,
            node("route:POST /api/sessions", NodeKind::Route, None, None),
        ];
        let mut handles = Edge::new(
            "route:POST /api/sessions",
            FN_ID,
            EdgeKind::Handles,
            Confidence::Exact,
        );
        handles.attrs.insert("candidates".into(), "2".into());
        handles
            .attrs
            .insert("matched".into(), "/api/sessions".into());
        graph.edges = vec![
            handles,
            Edge::new(
                "file:src/lib.rs",
                FN_ID,
                EdgeKind::Contains,
                Confidence::Exact,
            ),
            Edge::new(
                "file:src/lib.rs",
                "file:src/other.rs",
                EdgeKind::Imports,
                Confidence::Exact,
            ),
        ];
        Self { graph }
    }
}

impl NodeLookup for Fake {
    fn node(&self, id: &str) -> Option<&Node> {
        self.graph.nodes.iter().find(|n| n.id == id)
    }
    fn function_at(&self, file: &str, line: u32) -> Option<&Node> {
        self.graph.nodes.iter().find(|n| {
            n.file.as_deref() == Some(file)
                && n.span
                    .is_some_and(|s| s.start_line <= line && line <= s.end_line)
        })
    }
    fn code_function_at(&self, file: &str, line: u32) -> Option<&Node> {
        self.function_at(file, line)
            .filter(|n| n.name != "<module>")
    }
    fn functions_named(&self, name: &str) -> Vec<&Node> {
        self.graph
            .nodes
            .iter()
            .filter(|n| n.name == name || n.qualified_name == name)
            .collect()
    }
    fn nodes(&self) -> &[Node] {
        &self.graph.nodes
    }
}

impl GraphQueries for Fake {
    fn from_graph(graph: Graph) -> Self {
        Self { graph }
    }
    fn graph(&self) -> &Graph {
        &self.graph
    }
    fn incoming(&self, id: &str) -> Vec<Edge> {
        self.graph
            .edges
            .iter()
            .filter(|e| e.to == id)
            .cloned()
            .collect()
    }
    fn outgoing(&self, id: &str) -> Vec<Edge> {
        self.graph
            .edges
            .iter()
            .filter(|e| e.from == id)
            .cloned()
            .collect()
    }
    fn flow(&self, from: &str, _depth: u32, _kinds: &[EdgeKind]) -> Option<Subgraph> {
        self.node(from).map(|_| Subgraph {
            root: from.into(),
            ..Default::default()
        })
    }
    fn story(&self, from: &str, _depth: u32) -> Option<Story> {
        self.node(from).map(|_| Story {
            root: from.into(),
            ..Story::default()
        })
    }
    fn impact(&self, of: &str, _depth: u32) -> Option<Impact> {
        self.node(of).map(|_| Impact {
            target: of.into(),
            affected: vec![],
            entrypoints: vec![],
            edges: vec![],
        })
    }
    fn dead(&self) -> Vec<Node> {
        vec![]
    }
    fn entrypoints(&self) -> Vec<Node> {
        vec![]
    }
    fn with_effect(&self, _kind: EffectKind, _target: Option<&str>) -> Vec<Node> {
        vec![]
    }
    fn search(&self, _query: &str, _limit: usize) -> Vec<SearchHit> {
        vec![]
    }
    fn static_insights(&self, _opts: InsightOptions) -> Vec<Insight> {
        vec![
            Insight::IoInLoop {
                node: FN_ID.into(),
                effect: "db_read".into(),
                line: 3,
                observed_calls_per_parent: None,
            },
            Insight::Inefficient {
                node: FN_ID.into(),
                self_p95_nanos: None,
                complexity: "O(n^3)".into(),
                reasons: vec!["nested loops (depth 3)".into()],
            },
        ]
    }
    fn states(&self, domain: Option<&str>) -> StatesReport {
        let d = StateDomain {
            id: "domain:src/lib.rs#Status".into(),
            name: "Status".into(),
            file: "src/lib.rs".into(),
            language: Language::Rust,
            values: vec![],
            span: Span::default(),
        };
        StatesReport {
            domains: domain
                .is_none_or(|q| q == d.name)
                .then_some(DomainReport {
                    domain: d,
                    sites: vec![],
                })
                .into_iter()
                .collect(),
            columns: Vec::new(),
        }
    }
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hoshizora-test-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn temp_root() -> PathBuf {
    let dir = temp_dir();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/lib.rs"),
        "line one\nline two\nline three\nline four\n",
    )
    .unwrap();
    dir
}

fn rand_suffix() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

fn fake_clock() -> Arc<dyn Clock> {
    Arc::new(hoshizora_model::clock::FakeClock::at_secs(1_800_000_000))
}

fn fake_indexer() -> crate::projects::Indexer {
    crate::projects::in_process(|_root| Ok(Fake::new().graph))
}

fn app_state() -> Arc<AppState<Fake>> {
    AppState::new(
        temp_dir(),
        fake_indexer(),
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    )
}

fn path_project(id: &str, root: &Path) -> Project {
    Project {
        id: id.into(),
        name: id.into(),
        source: hoshizora_model::api::ProjectSource::Path {
            path: root.display().to_string(),
        },
        status: ProjectStatus::Indexing,
        error: None,
        commit: None,
        indexed_at: None,
        nodes: 0,
        edges: 0,
        services: vec![],
        tracked_ref: None,
        indexed_ref: None,
        seen_version: None,
        recent_versions: Vec::new(),
        auto_refresh: false,
    }
}

fn app() -> (Router, Arc<ProjectState<Fake>>) {
    let app_state = app_state();
    let root = temp_root();
    app_state.insert_ready(path_project("fake", &root), Fake::new(), root, None);
    let state = app_state.project_state(None).unwrap();
    (router(app_state), state)
}

async fn get_json(app: &Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn graph_and_node_detail_with_encoded_id() {
    let (app, _) = app();
    let (status, graph) = get_json(&app, "/api/graph").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 2);

    let encoded = "fn%3Asrc%2Flib.rs%23Store%3A%3Acreate";
    let (status, detail) = get_json(&app, &format!("/api/nodes/{encoded}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["node"]["id"], FN_ID);
    assert_eq!(detail["incoming"].as_array().unwrap().len(), 2);
    assert_eq!(detail["source"]["text"], "line two\nline three");
    assert!(detail["stats"].is_null());

    let (status, detail) = get_json(&app, "/api/nodes/route:POST%20/api/sessions").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["node"]["kind"], "route");

    let (status, _) = get_json(&app, "/api/nodes/fn:nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn slim_graph_strips_heavy_fields_and_compresses() {
    let (app, state) = app();
    let (status, slim) = get_json(&app, "/api/graph?detail=slim").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(slim["nodes"].as_array().unwrap().len(), 2);
    let edges = slim["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1, "handles kept, contains/imports dropped");
    assert_eq!(edges[0]["kind"], "handles");
    assert_eq!(edges[0]["attrs"], serde_json::json!({ "candidates": "2" }));
    let f = &slim["nodes"][0]["function"];
    assert_eq!(f["doc"], serde_json::Value::Null);
    assert_eq!(f["signature"], "");
    assert_eq!(f["params"], serde_json::json!([]));
    assert_eq!(f["complexity"]["basis"], serde_json::json!([]));
    assert_eq!(f["complexity"]["time"], "O(n)");
    assert_eq!(
        slim["nodes"][0]["effects"]["direct"],
        serde_json::json!([{
            "kind": "db_read", "target": "sessions", "via": "sqlx::query",
            "line": 3, "loop_depth": 1, "awaited": true, "rule": "rust.sqlx.query"
        }])
    );
    assert_eq!(
        slim["nodes"][0]["effects"]["transitive"],
        serde_json::json!(["db_read"])
    );
    assert!(state.slim_graph_json.len() < state.graph_json.len());

    let res = app
        .oneshot(
            Request::get("/api/graph")
                .header(header::ACCEPT_ENCODING, "gzip, br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let enc = res.headers()[header::CONTENT_ENCODING].to_str().unwrap();
    assert!(enc == "gzip" || enc == "br", "{enc}");
}

#[tokio::test]
async fn source_rejects_traversal_and_absolute_paths() {
    let (app, state) = app();
    let (status, src) = get_json(&app, "/api/source?file=src/lib.rs&start=1&end=2").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(src["text"], "line one\nline two");
    for bad in ["../../etc/passwd", "src/../../x", "/etc/passwd"] {
        let (status, _) = get_json(
            &app,
            &format!("/api/source?file={}", bad.replace('/', "%2F")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let outside = state.root.parent().unwrap().join("outside.txt");
    std::fs::write(&outside, "secret").unwrap();
    std::os::unix::fs::symlink(&outside, state.root.join("link.txt")).unwrap();
    let (status, _) = get_json(&app, "/api/source?file=link.txt").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get_json(&app, "/api/source?file=missing.rs").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn source_refuses_oversized_files_and_git_internals() {
    let (app, state) = app();
    let big = std::fs::File::create(state.root.join("dump.sql")).unwrap();
    big.set_len(MAX_SOURCE_BYTES + 1).unwrap();
    let (status, _) = get_json(&app, "/api/source?file=dump.sql&start=1&end=1").await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

    std::fs::create_dir_all(state.root.join(".git")).unwrap();
    std::fs::write(state.root.join(".git/config"), "[core]").unwrap();
    std::os::unix::fs::symlink(state.root.join(".git"), state.root.join("g")).unwrap();
    for bad in [".git/config", "./.git/config", "g/config"] {
        let (status, _) = get_json(
            &app,
            &format!("/api/source?file={}", bad.replace('/', "%2F")),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
}

fn kv(key: &str, value: &str) -> KeyValue {
    KeyValue {
        key: key.into(),
        value: Some(AnyValue {
            value: Some(any_value::Value::StringValue(value.into())),
        }),
        ..Default::default()
    }
}

fn export(
    trace_id: u8,
    span_id: u8,
    parent: Option<u8>,
    kind: span::SpanKind,
    start: u64,
    end: u64,
    attrs: Vec<KeyValue>,
) -> ExportTraceServiceRequest {
    ExportTraceServiceRequest {
        resource_spans: vec![ResourceSpans {
            resource: Some(Resource {
                attributes: vec![kv("service.name", "svc")],
                ..Default::default()
            }),
            scope_spans: vec![ScopeSpans {
                spans: vec![opentelemetry_proto::tonic::trace::v1::Span {
                    trace_id: vec![trace_id; 16],
                    span_id: vec![span_id; 8],
                    parent_span_id: parent.map(|p| vec![p; 8]).unwrap_or_default(),
                    name: "x".into(),
                    kind: kind as i32,
                    start_time_unix_nano: start,
                    end_time_unix_nano: end,
                    attributes: attrs,
                    ..Default::default()
                }],
                ..Default::default()
            }],
            schema_url: String::new(),
        }],
    }
}

async fn post(app: &Router, content_type: &str, body: Vec<u8>) -> StatusCode {
    app.clone()
        .oneshot(
            Request::post("/v1/traces")
                .header(header::CONTENT_TYPE, content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn health_version_and_ui_config() {
    let (app, _) = app();
    let (status, body) = get_json(&app, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    let (status, body) = get_json(&app, "/version").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        serde_json::json!({ "version": env!("CARGO_PKG_VERSION") })
    );
    let (_, body) = get_json(&app, "/api/config").await;
    assert_eq!(body, serde_json::json!({ "feedback_endpoint": null }));

    let configured = router_with(
        app_state(),
        UiConfig {
            feedback_endpoint: Some("https://feedback.example.com".into()),
        },
        kagi_owner::off(),
    );
    let (_, body) = get_json(&configured, "/api/config").await;
    assert_eq!(body["feedback_endpoint"], "https://feedback.example.com");
}

#[test]
fn indexed_at_comes_from_the_clock() {
    let app_state = app_state();
    let root = temp_root();
    let p = app_state.insert_ready(path_project("fake", &root), Fake::new(), root, None);
    assert_eq!(p.indexed_at.as_deref(), Some("2027-01-15T08:00:00Z"));
}

#[test]
fn stats_persist_and_restore_into_a_new_project_state() {
    let app_state = app_state();
    let root = temp_root();
    app_state.insert_ready(path_project("fake", &root), Fake::new(), root.clone(), None);
    let first = app_state.project_state(None).unwrap();
    let path = stats_path(&app_state.data_dir, "fake");

    first.persist_stats(&path);
    assert!(!path.exists());

    let span = RuntimeSpan {
        trace_id: "t".into(),
        span_id: "s".into(),
        parent_span_id: None,
        service: "svc".into(),
        name: "op".into(),
        kind: hoshizora_model::SpanKind::Internal,
        start_unix_nanos: 0,
        end_unix_nanos: 7,
        error: false,
        attrs: BTreeMap::new(),
        node: Some(FN_ID.into()),
        join: None,
    };
    first.runtime().ingest(vec![span], 7);
    persist_all_stats(&app_state);
    assert!(path.exists());

    let second = ProjectState::new(Fake::new(), root, RuntimeConfig::default(), fake_clock());
    second.restore_stats(&path);
    second.restore_stats(&path);
    let stats = second.runtime().node_stats(FN_ID, 7).unwrap();
    assert_eq!(stats.count, 1);
    assert_eq!(stats.total_nanos, 7);
    assert_eq!(second.runtime().traces(10).len(), 0);
    let mut rx = second.events.subscribe();
    second.publish_stats();
    assert!(matches!(rx.try_recv().unwrap(), LiveEvent::Stats { stats } if stats.len() == 1));
}

#[tokio::test]
async fn otlp_ingest_updates_stats_traces_and_stream() {
    let (app, state) = app();
    let mut rx = state.events.subscribe();
    let now = state.now();

    let server = export(
        1,
        1,
        None,
        span::SpanKind::Server,
        now,
        now + 100,
        vec![
            kv("http.route", "/api/sessions"),
            kv("http.request.method", "POST"),
        ],
    );
    assert_eq!(
        post(&app, "application/x-protobuf", server.encode_to_vec()).await,
        StatusCode::OK
    );

    let child = export(
        1,
        2,
        Some(1),
        span::SpanKind::Internal,
        now + 10,
        now + 60,
        vec![
            kv("code.file.path", "/abs/src/lib.rs"),
            kv("code.line.number", "2"),
        ],
    );
    assert_eq!(
        post(
            &app,
            "application/json",
            serde_json::to_vec(&child).unwrap()
        )
        .await,
        StatusCode::OK
    );

    assert_eq!(
        post(&app, "application/json", b"not json".to_vec()).await,
        StatusCode::BAD_REQUEST
    );

    let (status, stats) = get_json(&app, "/api/runtime/stats").await;
    assert_eq!(status, StatusCode::OK);
    let by_node: BTreeMap<String, &serde_json::Value> = stats
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["node"].as_str().unwrap().to_string(), s))
        .collect();
    assert_eq!(by_node["route:POST /api/sessions"]["count"], 1);
    assert_eq!(by_node["route:POST /api/sessions"]["self_nanos"], 50);
    assert_eq!(by_node[FN_ID]["total_nanos"], 50);

    let (_, traces) = get_json(&app, "/api/runtime/traces?limit=10").await;
    assert_eq!(traces.as_array().unwrap().len(), 1);
    assert_eq!(traces[0]["root_node"], "route:POST /api/sessions");
    let trace_id = traces[0]["trace_id"].as_str().unwrap().to_string();
    let (status, trace) = get_json(&app, &format!("/api/runtime/traces/{trace_id}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(trace["spans"].as_array().unwrap().len(), 2);
    assert_eq!(trace["spans"][1]["join"], "code_location");

    let (_, detail) = get_json(&app, "/api/nodes/fn%3Asrc%2Flib.rs%23Store%3A%3Acreate").await;
    assert_eq!(detail["stats"]["count"], 1);

    match rx.try_recv().unwrap() {
        LiveEvent::Span { span } => {
            assert_eq!(span.node.as_deref(), Some("route:POST /api/sessions"))
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(rx.try_recv().unwrap(), LiveEvent::Span { .. }));
    state.publish_stats();
    match rx.try_recv().unwrap() {
        LiveEvent::Stats { stats } => assert_eq!(stats.len(), 2),
        other => panic!("{other:?}"),
    }
    state.publish_stats();
    assert!(rx.try_recv().is_err());

    let (_, insights) = get_json(&app, "/api/insights").await;
    let kinds = |v: &serde_json::Value| -> Vec<String> {
        v["insights"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(kinds(&insights), ["io_in_loop"]);
    let (_, insights) = get_json(&app, "/api/insights?inefficient=true").await;
    assert_eq!(kinds(&insights), ["inefficient", "io_in_loop"]);
}

#[tokio::test]
async fn cors_preflight_from_browser_origin() {
    let (app, _) = app();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/v1/traces")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "content-type, x-custom",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
    assert_eq!(
        res.headers()[header::ACCESS_CONTROL_ALLOW_CREDENTIALS],
        "true"
    );
    let headers = res.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS]
        .to_str()
        .unwrap()
        .to_ascii_lowercase();
    assert!(headers.contains("content-type"), "{headers}");
    assert!(headers.contains("x-custom"), "{headers}");
    let methods = res.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
        .to_str()
        .unwrap();
    assert_eq!(methods, "POST");

    let res = app
        .oneshot(
            Request::post("/v1/traces")
                .header(header::ORIGIN, "http://localhost:5173")
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "http://localhost:5173"
    );
}

#[tokio::test]
async fn other_origins_get_no_cors_headers_outside_the_span_route() {
    let (app, _) = app();
    for (method, uri) in [
        ("GET", "/api/projects"),
        ("GET", "/api/source?file=src/lib.rs"),
        ("GET", "/api/config"),
        ("GET", "/healthz"),
        ("OPTIONS", "/api/projects"),
        ("OPTIONS", "/api/projects/fake"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(header::ORIGIN, "https://evil.example")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "DELETE")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        for name in [
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            header::ACCESS_CONTROL_ALLOW_METHODS,
        ] {
            assert!(!res.headers().contains_key(&name), "{method} {uri} {name}");
        }
    }
}

#[tokio::test]
async fn cross_site_writes_are_refused() {
    let (app, _) = app();
    let send = |method: &str, uri: &str, headers: &[(&str, &str)]| {
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = app.clone().oneshot(req.body(Body::empty()).unwrap());
        async move { res.await.unwrap().status() }
    };
    for headers in [
        &[("sec-fetch-site", "cross-site")][..],
        &[("sec-fetch-site", "same-site")],
        &[("origin", "https://evil.example"), ("host", "map.example")],
        &[("origin", "null"), ("host", "map.example")],
    ] {
        for (method, uri) in [
            ("POST", "/api/purge"),
            ("POST", "/api/projects/fake/purge"),
            ("POST", "/api/projects/fake/reindex"),
            ("POST", "/api/projects"),
            ("PATCH", "/api/projects/fake"),
            ("DELETE", "/api/projects/fake"),
        ] {
            assert_eq!(
                send(method, uri, headers).await,
                StatusCode::FORBIDDEN,
                "{method} {uri} {headers:?}"
            );
        }
    }
    for headers in [
        &[][..],
        &[("sec-fetch-site", "same-origin")],
        &[("sec-fetch-site", "none")],
        &[("origin", "https://map.example"), ("host", "map.example")],
    ] {
        assert_eq!(
            send("POST", "/api/purge", headers).await,
            StatusCode::OK,
            "{headers:?}"
        );
    }
    assert_eq!(
        send("GET", "/api/graph", &[("sec-fetch-site", "cross-site")]).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn queries_and_viewer_placeholder() {
    let (app, _) = app();
    let (status, flow) = get_json(
        &app,
        &format!(
            "/api/flow?from={}&kinds=calls,spawns",
            FN_ID.replace('#', "%23")
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(flow["root"], FN_ID);
    let (status, _) = get_json(&app, "/api/flow?from=nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get_json(&app, "/api/flow?from=nope&kinds=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get_json(&app, "/api/effects?kind=db_write").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = get_json(&app, "/api/effects?kind=nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, states) = get_json(&app, "/api/states").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(states["domains"][0]["name"], "Status");
    let (_, states) = get_json(&app, "/api/states?domain=Nope").await;
    assert_eq!(states["domains"].as_array().unwrap().len(), 0);

    for uri in ["/", "/some/spa/route"] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{uri}");
        assert!(
            res.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
    }
    let res = app
        .oneshot(
            Request::get("/assets/missing.js")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

fn settled(projects: &[Project]) -> bool {
    projects
        .iter()
        .all(|p| matches!(p.status, ProjectStatus::Ready | ProjectStatus::Failed))
}

async fn wait_ready<Q: GraphQueries>(state: &AppState<Q>, id: &str) -> Project {
    let done = |list: &[Project]| {
        list.iter()
            .any(|p| p.id == id && matches!(p.status, ProjectStatus::Ready | ProjectStatus::Failed))
    };
    tokio::time::timeout(Duration::from_secs(120), state.wait_until(done))
        .await
        .unwrap_or_else(|_| panic!("{id} never finished"));
    state.get(id).unwrap()
}

#[tokio::test]
async fn prefixed_routes_target_their_project_and_unprefixed_the_first() {
    let app_state = app_state();
    let root_a = temp_root();
    let root_b = temp_root();
    std::fs::write(root_b.join("src/lib.rs"), "b one\nb two\n").unwrap();
    let mut b = Fake::new();
    b.graph.nodes.push(node(
        "fn:src/b.rs#only_in_b",
        NodeKind::Function,
        None,
        None,
    ));
    app_state.insert_ready(path_project("a", &root_a), Fake::new(), root_a, None);
    app_state.insert_ready(path_project("b", &root_b), b, root_b, None);
    let app = router(Arc::clone(&app_state));

    let (status, list) = get_json(&app, "/api/projects").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list[0]["id"], "a");
    assert_eq!(list[1]["id"], "b");
    assert_eq!(list[1]["nodes"], 3);
    assert_eq!(list[1]["status"], "ready");

    let (_, g) = get_json(&app, "/api/graph").await;
    assert_eq!(g["nodes"].as_array().unwrap().len(), 2);
    let (_, g) = get_json(&app, "/api/projects/a/graph").await;
    assert_eq!(g["nodes"].as_array().unwrap().len(), 2);
    let (_, g) = get_json(&app, "/api/projects/b/graph?detail=slim").await;
    assert_eq!(g["nodes"].as_array().unwrap().len(), 3);

    let (status, d) = get_json(&app, "/api/projects/b/nodes/fn:src/b.rs%23only_in_b").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(d["node"]["id"], "fn:src/b.rs#only_in_b");
    let (status, _) = get_json(&app, "/api/projects/a/nodes/fn:src/b.rs%23only_in_b").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get_json(&app, "/api/projects/zz/graph").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, s) = get_json(&app, "/api/projects/b/source?file=src/lib.rs").await;
    assert_eq!(s["text"], "b one\nb two");
    let (_, s) = get_json(&app, "/api/source?file=src/lib.rs&end=1").await;
    assert_eq!(s["text"], "line one");
    let (status, _) = get_json(&app, "/api/projects/b/source?file=..%2Fx").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    for uri in [
        "/api/projects/b/search?q=x",
        "/api/projects/b/entrypoints",
        "/api/projects/b/dead",
        "/api/projects/b/effects?kind=db_write",
        "/api/projects/b/insights",
        "/api/projects/b/runtime/stats",
        "/api/projects/b/runtime/traces",
        "/api/projects/b/story?from=fn:src/b.rs%23only_in_b",
        "/api/projects/b/flow?from=fn:src/b.rs%23only_in_b",
        "/api/projects/b/impact?of=fn:src/b.rs%23only_in_b",
    ] {
        let (status, _) = get_json(&app, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
    }
    let (status, _) = get_json(&app, "/api/projects/a/flow?from=fn:src/b.rs%23only_in_b").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let res = app
        .clone()
        .oneshot(
            Request::delete("/api/projects/a")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let (_, g) = get_json(&app, "/api/graph").await;
    assert_eq!(g["nodes"].as_array().unwrap().len(), 3, "b is now first");
    let (status, _) = get_json(&app, "/api/projects/a").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn no_project_is_404_and_pending_project_is_409() {
    let app_state = app_state();
    let app = router(Arc::clone(&app_state));
    let (status, body) = get_json(&app, "/api/graph").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"], "project not found");

    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let slow = crate::projects::in_process(move |_root| {
        let _ = gate.lock().unwrap().recv();
        Ok(Fake::new().graph)
    });
    let app_state = AppState::<Fake>::new(
        temp_dir(),
        slow,
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    );
    let app = router(Arc::clone(&app_state));
    let p = app_state.add_path(&temp_root(), None).unwrap();
    assert_eq!(p.status, ProjectStatus::Indexing);
    let (status, body) = get_json(&app, &format!("/api/projects/{}/graph", p.id)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["status"], "indexing");
    let (status, body) = get_json(&app, "/api/search?q=x").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["status"], "indexing");
    release.send(()).unwrap();
    let ready = wait_ready(&app_state, &p.id).await;
    assert_eq!(ready.status, ProjectStatus::Ready);
    assert_eq!(ready.nodes, 2);
    assert!(ready.indexed_at.unwrap().ends_with('Z'));
    assert!(app_state.graph_path(&p.id).exists());
    let (status, _) = get_json(&app, "/api/search?q=x").await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn registry_round_trips_through_projects_json() {
    let data_dir = temp_dir();
    let root = temp_root();
    let first = AppState::new(
        data_dir.clone(),
        fake_indexer(),
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    );
    let mut p = path_project("fake", &root);
    p.services = vec!["api".into()];
    first.insert_ready(p, Fake::new(), root.clone(), None);
    let mut git = AddProject {
        url: "https://127.0.0.1:9/DorskFR/hoshizora".into(),
        ..Default::default()
    };
    git.services = vec!["web".into()];
    let added = first.add_git(git.clone()).unwrap();
    assert_eq!(added.id, "dorskfr-hoshizora");
    assert_eq!(added.status, ProjectStatus::Cloning);
    assert_eq!(
        first.add_git(git).unwrap().id,
        added.id,
        "same url → same project"
    );
    let other = first
        .add_git(AddProject {
            url: "https://127.0.0.1:9/dorskfr/hoshizora.git".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(other.id, "dorskfr-hoshizora-2");
    wait_ready(&first, &added.id).await;
    wait_ready(&first, &other.id).await;
    assert_eq!(first.get(&added.id).unwrap().status, ProjectStatus::Failed);

    let saved: Vec<Project> =
        serde_json::from_str(&std::fs::read_to_string(data_dir.join("projects.json")).unwrap())
            .unwrap();
    assert_eq!(saved.len(), 3);
    assert_eq!(saved[0].id, "fake");
    assert_eq!(saved[0].services, vec!["api".to_string()]);
    assert_eq!(saved[1].services, vec!["web".to_string()]);
    assert_eq!(saved[1].status, ProjectStatus::Failed);
    assert!(
        saved[1]
            .error
            .as_deref()
            .unwrap()
            .contains("git clone failed")
    );

    let second: Arc<AppState<Fake>> = AppState::new(
        data_dir,
        fake_indexer(),
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    );
    assert_eq!(second.restore().unwrap(), 3);
    let restored = second.list();
    assert_eq!(restored[0].id, "fake");
    assert_eq!(
        restored[0].status,
        ProjectStatus::Ready,
        "graph file was loaded"
    );
    assert_eq!(
        restored[1].status,
        ProjectStatus::Cloning,
        "clone missing → re-clone"
    );
    assert!(second.project_state(Some("fake")).is_ok());
    let err = second
        .project_state(Some("dorskfr-hoshizora"))
        .err()
        .unwrap();
    assert!(matches!(err.kind, ErrorKind::NotReady(_)), "{err:?}");
}

#[tokio::test]
async fn add_project_validates_url_and_returns_202() {
    let app_state = app_state();
    let app = router(Arc::clone(&app_state));
    for bad in [
        "file:///etc",
        "/tmp/repo",
        "../x",
        "http://github.com/a/b",
        "-c x",
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::post("/api/projects")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::json!({ "url": bad }).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/projects")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "url": "https://github.com/Tokio-RS/mini-redis", "name": "redis", "ref": "--bad" })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let res = app
        .clone()
        .oneshot(
            Request::post("/api/projects")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "url": "https://github.com/Tokio-RS/mini-redis", "name": "redis" })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let body: serde_json::Value =
        serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(body["id"], "tokio-rs-mini-redis");
    assert_eq!(body["name"], "redis");
    assert_eq!(body["source"]["kind"], "git");
    assert_eq!(body["status"], "cloning");
    let (status, p) = get_json(&app, "/api/projects/tokio-rs-mini-redis").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(p["id"], "tokio-rs-mini-redis");
    wait_ready(&app_state, "tokio-rs-mini-redis").await;
}

fn export_for(service: &str, trace: u8, attrs: Vec<KeyValue>) -> Vec<u8> {
    let mut req = export(trace, 1, None, span::SpanKind::Internal, 10, 20, attrs);
    req.resource_spans[0].resource.as_mut().unwrap().attributes = vec![kv("service.name", service)];
    req.encode_to_vec()
}

async fn post_to(app: &Router, uri: &str, headers: &[(&str, &str)], body: Vec<u8>) -> StatusCode {
    let mut req = Request::post(uri).header(header::CONTENT_TYPE, "application/x-protobuf");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    app.clone()
        .oneshot(req.body(Body::from(body)).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn otlp_rejects_gzip_bomb_and_oversized_body_with_413() {
    use std::io::Read;
    let (app, _) = app();
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    std::io::copy(
        &mut std::io::repeat(0).take(otlp::MAX_DECODED_BYTES + 1),
        &mut enc,
    )
    .unwrap();
    let bomb = enc.finish().unwrap();
    assert!(bomb.len() < OTLP_MAX_BODY_BYTES);
    assert_eq!(
        post_to(&app, "/v1/traces", &[("content-encoding", "gzip")], bomb).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(
        post_to(&app, "/v1/traces", &[], vec![0; OTLP_MAX_BODY_BYTES + 1]).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
}

#[tokio::test]
async fn otlp_router_ingests_traces_and_serves_nothing_else() {
    let app_state = app_state();
    let root = temp_root();
    app_state.insert_ready(path_project("fake", &root), Fake::new(), root, None);
    let otlp = otlp_router(Arc::clone(&app_state));

    for (method, uri) in [
        ("POST", "/api/purge"),
        ("GET", "/api/projects"),
        ("POST", "/api/projects"),
        ("DELETE", "/api/projects/fake"),
        ("POST", "/api/projects/fake/purge"),
        ("POST", "/api/projects/fake/reindex"),
        ("GET", "/api/source?file=src/lib.rs"),
        ("GET", "/api/projects/fake/source?file=src/lib.rs"),
        ("GET", "/api/runtime/traces"),
        ("GET", "/"),
    ] {
        let req = Request::builder().method(method).uri(uri);
        let res = otlp
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{method} {uri}");
    }

    let spans = export_for("svc", 1, vec![]);
    assert_eq!(
        post_to(&otlp, "/v1/traces?project=fake", &[], spans).await,
        StatusCode::OK
    );
    let project = app_state.project_state(None).unwrap();
    assert_eq!(project.runtime().traces(10).len(), 1);
}

#[tokio::test]
async fn otlp_routes_by_service_name_header_query_and_code_location() {
    let app_state = app_state();
    let root_a = temp_root();
    let root_b = temp_root();
    let mut pa = path_project("a", &root_a);
    pa.services = vec!["svc-a".into()];
    app_state.insert_ready(pa, Fake::new(), root_a, None);
    let mut b = Fake::new();
    b.graph.nodes[0].file = Some("src/b.rs".into());
    b.graph.nodes[0].id = "fn:src/b.rs#B::go".into();
    app_state.insert_ready(path_project("b", &root_b), b, root_b, None);
    let app = router(Arc::clone(&app_state));
    let a = app_state.project_state(Some("a")).unwrap();
    let b = app_state.project_state(Some("b")).unwrap();
    let mut rx_a = a.events.subscribe();
    let mut rx_b = b.events.subscribe();

    let loc_b = vec![
        kv("code.file.path", "/x/src/b.rs"),
        kv("code.line.number", "2"),
    ];
    assert_eq!(
        post_to(
            &app,
            "/v1/traces",
            &[],
            export_for("svc-a", 1, loc_b.clone())
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        post_to(
            &app,
            "/v1/traces",
            &[("x-hoshizora-project", "b")],
            export_for("other", 2, vec![])
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        post_to(
            &app,
            "/v1/traces?project=b",
            &[],
            export_for("other", 3, vec![])
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        post_to(&app, "/v1/traces", &[], export_for("other", 4, loc_b)).await,
        StatusCode::OK
    );
    assert_eq!(
        post_to(&app, "/v1/traces", &[], export_for("other", 5, vec![])).await,
        StatusCode::OK
    );
    assert_eq!(
        post_to(
            &app,
            "/v1/traces",
            &[("x-hoshizora-project", "nope")],
            export_for("other", 6, vec![])
        )
        .await,
        StatusCode::NOT_FOUND
    );

    let (_, ta) = get_json(&app, "/api/projects/a/runtime/traces").await;
    let (_, tb) = get_json(&app, "/api/projects/b/runtime/traces").await;
    let ids = |t: &serde_json::Value| -> Vec<String> {
        let mut v: Vec<String> = t
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["trace_id"].as_str().unwrap().to_string())
            .collect();
        v.sort();
        v
    };
    assert_eq!(ids(&ta), vec!["01".repeat(16)]);
    assert_eq!(
        ids(&tb),
        vec!["02".repeat(16), "03".repeat(16), "04".repeat(16)]
    );
    let (_, unprefixed) = get_json(&app, "/api/runtime/traces").await;
    assert_eq!(ids(&unprefixed), ids(&ta));

    let mut seen_a = 0;
    while rx_a.try_recv().is_ok() {
        seen_a += 1;
    }
    let mut seen_b = 0;
    while rx_b.try_recv().is_ok() {
        seen_b += 1;
    }
    assert_eq!((seen_a, seen_b), (1, 3));
}

#[tokio::test]
async fn a_removed_project_leaves_nothing_for_its_id() {
    let app_state = app_state();
    let app = router(Arc::clone(&app_state));
    let root = temp_root();
    let id = app_state.add_path(&root, None).unwrap().id;
    wait_ready(&app_state, &id).await;
    let old = app_state.project_state(Some(&id)).unwrap();
    let loc = vec![
        kv("code.file.path", "/x/src/lib.rs"),
        kv("code.line.number", "2"),
    ];
    assert_eq!(
        post_to(&app, "/v1/traces", &[], export_for("svc", 1, loc)).await,
        StatusCode::OK
    );
    let stats = stats_path(&app_state.data_dir, &id);
    old.persist_stats(&stats);
    assert!(stats.exists());
    let graph = app_state.graph_path(&id);
    for sibling in [
        graph.with_extension("json.partial"),
        stats.with_extension("json.1-0.tmp"),
    ] {
        std::fs::write(sibling, "x").unwrap();
    }
    let neighbour = graph.with_file_name(format!("{id}-2.json"));
    std::fs::write(&neighbour, "x").unwrap();

    let delete = Request::delete(format!("/api/projects/{id}"));
    let res = app
        .clone()
        .oneshot(delete.body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    old.persist_stats(&stats);
    let left = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    assert_eq!(left(stats.parent().unwrap()), 0);
    assert_eq!(left(graph.parent().unwrap()), 1);
    assert!(neighbour.exists());

    assert_eq!(app_state.add_path(&root, None).unwrap().id, id);
    wait_ready(&app_state, &id).await;
    let new = app_state.project_state(Some(&id)).unwrap();
    new.restore_stats(&stats);
    assert!(new.runtime().stats(new.now()).is_empty());
}

#[tokio::test]
async fn a_project_being_rebuilt_cannot_be_removed() {
    let (release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let app_state = AppState::<Fake>::new(
        temp_dir(),
        crate::projects::in_process(move |_root| {
            let _ = gate.lock().unwrap().recv();
            Ok(Fake::new().graph)
        }),
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    );
    let id = app_state.add_path(&temp_root(), None).unwrap().id;
    let refused = app_state.remove(&id).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::NotReady(ProjectStatus::Indexing));
    release.send(()).unwrap();
    wait_ready(&app_state, &id).await;
    assert!(app_state.graph_path(&id).exists());
    app_state.remove(&id).unwrap();
    assert!(!app_state.graph_path(&id).exists());
}

#[tokio::test]
async fn spans_of_a_project_that_is_not_ready_are_dropped_alone() {
    let (_release, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let app_state = AppState::<Fake>::new(
        temp_dir(),
        crate::projects::in_process(move |_root| {
            let _ = gate.lock().unwrap().recv();
            Ok(Fake::new().graph)
        }),
        RuntimeConfig::default(),
        Default::default(),
        fake_clock(),
    );
    let root = temp_root();
    let mut ready = path_project("ready", &root);
    ready.services = vec!["svc-ready".into()];
    app_state.insert_ready(ready, Fake::new(), root, None);
    let pending = app_state
        .add_path(&temp_root(), Some("Pending".into()))
        .unwrap()
        .id;
    let app = router(Arc::clone(&app_state));

    let batch = |trace: u8| {
        let part = |service: &str, trace| {
            ExportTraceServiceRequest::decode(export_for(service, trace, vec![]).as_slice())
                .unwrap()
                .resource_spans
        };
        let mut resource_spans = part("other", trace);
        resource_spans.extend(part("svc-ready", trace + 1));
        ExportTraceServiceRequest { resource_spans }
    };
    let send = |hint: String, mime: &'static str, body: Vec<u8>| {
        let req = Request::post("/v1/traces")
            .header(header::CONTENT_TYPE, mime)
            .header("x-hoshizora-project", hint)
            .body(Body::from(body))
            .unwrap();
        let res = app.clone().oneshot(req);
        async move {
            let res = res.await.unwrap();
            let status = res.status();
            (status, res.into_body().collect().await.unwrap().to_bytes())
        }
    };
    let ingested = || {
        app_state
            .project_state(Some("ready"))
            .unwrap()
            .runtime()
            .traces(10)
            .len()
    };

    let (status, body) = send(
        pending.clone(),
        otlp::CONTENT_TYPE_PROTOBUF,
        batch(1).encode_to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let partial = ExportTraceServiceResponse::decode(body)
        .unwrap()
        .partial_success
        .unwrap();
    assert_eq!(partial.rejected_spans, 1);
    assert!(partial.error_message.contains(&pending), "{partial:?}");
    assert_eq!(ingested(), 1);

    let (status, body) = send(
        "Pending".into(),
        otlp::CONTENT_TYPE_JSON,
        serde_json::to_vec(&batch(3)).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["partialSuccess"]["rejectedSpans"], "1");
    assert_eq!(ingested(), 2);

    let (status, _) = send(
        "nope".into(),
        otlp::CONTENT_TYPE_PROTOBUF,
        batch(5).encode_to_vec(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(ingested(), 3, "the placed span is kept");
    assert!(!app_state.first_drop(&pending), "already logged");
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test]
async fn clones_indexes_reindexes_and_deletes_a_local_bare_repo() {
    let dir = temp_dir();
    let work = dir.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "one"]);
    let first_commit = git(&work, &["rev-parse", "HEAD"]);
    let bare = dir.join("origin.git");
    git(
        &dir,
        &[
            "clone",
            "-q",
            "--bare",
            work.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );

    let indexer = crate::projects::in_process(|root| crate::build_graph(root, None, None));
    let app_state: Arc<AppState<crate::graph::GraphIndex>> = AppState::new(
        dir.join("data"),
        indexer,
        RuntimeConfig::default(),
        crate::git::GitOptions {
            allow_file_urls: true,
            timeout: Some(Duration::from_secs(60)),
            ..Default::default()
        },
        fake_clock(),
    );
    let app = router(Arc::clone(&app_state));
    let url = format!("file://{}", bare.display());
    let p = app_state
        .add_git(AddProject {
            url: url.clone(),
            r#ref: Some("main".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(p.id.ends_with("-origin"), "{}", p.id);
    let id = p.id.clone();
    let wait = |id: String| {
        let s = Arc::clone(&app_state);
        async move { wait_ready(&s, &id).await }
    };
    let ready = wait(p.id.clone()).await;
    assert_eq!(ready.status, ProjectStatus::Ready, "{:?}", ready.error);
    assert_eq!(ready.commit.as_deref(), Some(first_commit.as_str()));
    assert!(ready.nodes > 0);
    assert!(app_state.repo_dir(&p.id).join("src/lib.rs").exists());
    let (status, hits) = get_json(&app, &format!("/api/projects/{id}/search?q=alpha")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        hits.as_array()
            .unwrap()
            .iter()
            .any(|h| h["node"]["name"] == "alpha" || h["name"] == "alpha"),
        "{hits}"
    );
    let (status, src) = get_json(&app, &format!("/api/projects/{id}/source?file=src/lib.rs")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(src["text"], "pub fn alpha() {}");

    std::fs::write(
        work.join("src/lib.rs"),
        "pub fn alpha() {}\npub fn beta() {}\n",
    )
    .unwrap();
    git(&work, &["commit", "-q", "-am", "two"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "main"]);
    let second_commit = git(&work, &["rev-parse", "HEAD"]);
    let res = app
        .clone()
        .oneshot(
            Request::post(format!("/api/projects/{id}/reindex"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::ACCEPTED);
    let ready2 = wait(p.id.clone()).await;
    assert_eq!(ready2.status, ProjectStatus::Ready, "{:?}", ready2.error);
    assert_eq!(ready2.commit.as_deref(), Some(second_commit.as_str()));
    assert!(ready2.nodes > ready.nodes);
    let (_, g) = get_json(&app, &format!("/api/projects/{id}/graph?detail=slim")).await;
    assert!(
        g["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["name"] == "beta")
    );

    app_state.remove(&id).unwrap();
    assert!(!app_state.repo_dir(&id).exists());
    assert!(!app_state.graph_path(&id).exists());
    assert!(app_state.list().is_empty());
}

async fn post_json(app: &Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(Request::post(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

async fn patch_json(app: &Router, uri: &str, body: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(
            Request::patch(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

#[tokio::test]
async fn auto_refresh_is_opt_in_and_persisted() {
    let app_state = app_state();
    let root = temp_root();
    app_state.insert_ready(
        path_project("local", &root),
        Fake::new(),
        root.clone(),
        None,
    );
    let mut git = path_project("remote", &root);
    git.source = hoshizora_model::api::ProjectSource::Git {
        url: "https://127.0.0.1:9/a/b".into(),
        r#ref: None,
    };
    app_state.insert_ready(git, Fake::new(), root, None);
    let app = router(Arc::clone(&app_state));

    let (_, listed) = get_json(&app, "/api/projects").await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["auto_refresh"] == false),
        "{listed}"
    );

    let (status, body) = patch_json(&app, "/api/projects/local", r#"{"auto_refresh":true}"#).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, body) = patch_json(&app, "/api/projects/nope", r#"{"auto_refresh":true}"#).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, body) = patch_json(&app, "/api/projects/remote", r#"{"auto_refresh":true}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["auto_refresh"], true);
    let (status, body) = patch_json(&app, "/api/projects/remote", "{}").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["auto_refresh"], true,
        "absent field leaves it unchanged"
    );

    let saved: Vec<Project> = serde_json::from_str(
        &std::fs::read_to_string(app_state.data_dir.join("projects.json")).unwrap(),
    )
    .unwrap();
    let flags: Vec<(&str, bool)> = saved
        .iter()
        .map(|p| (p.id.as_str(), p.auto_refresh))
        .collect();
    assert_eq!(flags, vec![("local", false), ("remote", true)]);

    let (status, body) =
        patch_json(&app, "/api/projects/remote", r#"{"auto_refresh":false}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!app_state.get("remote").unwrap().auto_refresh);
}

#[tokio::test]
async fn purges_clones_keeps_graphs_and_reindex_restores_them() {
    let dir = temp_dir();
    let work = dir.join("work");
    std::fs::create_dir_all(work.join("src")).unwrap();
    std::fs::write(work.join("src/lib.rs"), "pub fn alpha() {}\n").unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "one"]);
    let bare = dir.join("origin.git");
    git(
        &dir,
        &[
            "clone",
            "-q",
            "--bare",
            work.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let local = dir.join("local");
    std::fs::create_dir_all(local.join("src")).unwrap();
    std::fs::write(local.join("src/lib.rs"), "pub fn gamma() {}\n").unwrap();

    let indexer = crate::projects::in_process(|root| crate::build_graph(root, None, None));
    let make_state = || {
        AppState::<crate::graph::GraphIndex>::new(
            dir.join("data"),
            Arc::clone(&indexer),
            RuntimeConfig::default(),
            crate::git::GitOptions {
                allow_file_urls: true,
                timeout: Some(Duration::from_secs(60)),
                ..Default::default()
            },
            fake_clock(),
        )
    };
    let app_state = make_state();
    let app = router(Arc::clone(&app_state));
    let git_id = app_state
        .add_git(AddProject {
            url: format!("file://{}", bare.display()),
            r#ref: Some("main".into()),
            ..Default::default()
        })
        .unwrap()
        .id;
    let path_id = app_state.add_path(&local, None).unwrap().id;
    let wait = |s: &Arc<AppState<crate::graph::GraphIndex>>| {
        let s = Arc::clone(s);
        async move {
            tokio::time::timeout(Duration::from_secs(120), s.wait_until(settled))
                .await
                .expect("never finished");
            s.list()
        }
    };
    for p in wait(&app_state).await {
        assert_eq!(p.status, ProjectStatus::Ready, "{:?}", p.error);
    }
    let repo = app_state.repo_dir(&git_id);
    assert!(repo.join("src/lib.rs").exists());

    let (status, storage) = get_json(&app, "/api/storage").await;
    assert_eq!(status, StatusCode::OK, "{storage}");
    let entry = |s: &serde_json::Value, id: &str| {
        s["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .unwrap()
    };
    let before = entry(&storage, &git_id);
    assert!(before["clone_bytes"].as_u64().unwrap() > 0, "{storage}");
    assert!(before["graph_bytes"].as_u64().unwrap() > 0);
    assert!(entry(&storage, &path_id)["clone_bytes"].is_null());
    assert_eq!(storage["clone_bytes"], before["clone_bytes"]);
    assert!(storage["disk"]["total_bytes"].as_u64().unwrap() > 0);

    let (status, body) = post_json(&app, &format!("/api/projects/{path_id}/purge")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(local.join("src/lib.rs").exists());

    let (status, purged) = post_json(&app, &format!("/api/projects/{git_id}/purge")).await;
    assert_eq!(status, StatusCode::OK, "{purged}");
    assert_eq!(purged["id"], git_id);
    assert_eq!(purged["freed_bytes"], before["clone_bytes"]);
    assert!(!repo.exists());
    let p = app_state.get(&git_id).unwrap();
    assert_eq!(p.status, ProjectStatus::Ready);
    assert!(p.nodes > 0);
    let (status, hits) = get_json(&app, &format!("/api/projects/{git_id}/search?q=alpha")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!hits.as_array().unwrap().is_empty());
    let (status, err) = get_json(
        &app,
        &format!("/api/projects/{git_id}/source?file=src/lib.rs"),
    )
    .await;
    assert_eq!(status, StatusCode::GONE, "{err}");
    assert_eq!(err["error"], SOURCE_UNAVAILABLE);
    let (_, storage) = get_json(&app, "/api/storage").await;
    assert!(entry(&storage, &git_id)["clone_bytes"].is_null());
    assert_eq!(storage["clone_bytes"], 0);
    let (status, again) = post_json(&app, &format!("/api/projects/{git_id}/purge")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["freed_bytes"], 0);

    let restarted = make_state();
    assert_eq!(restarted.restore().unwrap(), 2);
    let restored = restarted.get(&git_id).unwrap();
    assert_eq!(
        restored.status,
        ProjectStatus::Ready,
        "{:?}",
        restored.error
    );
    assert!(!repo.exists());

    let (status, _) = post_json(&app, &format!("/api/projects/{git_id}/reindex")).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    for p in wait(&app_state).await {
        assert_eq!(p.status, ProjectStatus::Ready, "{:?}", p.error);
    }
    assert!(repo.join("src/lib.rs").exists());
    let (status, src) = get_json(
        &app,
        &format!("/api/projects/{git_id}/source?file=src/lib.rs"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{src}");
    assert_eq!(src["text"], "pub fn alpha() {}");

    let (status, report) = post_json(&app, "/api/purge").await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let ids: Vec<&str> = report["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [git_id.as_str()]);
    assert!(report["freed_bytes"].as_u64().unwrap() > 0);
    assert_eq!(report["freed_bytes"], report["projects"][0]["freed_bytes"]);
    assert!(!repo.exists());
    assert!(local.join("src/lib.rs").exists());
    assert_eq!(
        app_state.get(&path_id).unwrap().status,
        ProjectStatus::Ready
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn passkeys_sit_beside_the_open_map() {
    let url = "https://map.example".parse().unwrap();
    let owner =
        kagi_owner::Owner::new("hoshizora", &url, kagi_owner::MemoryStore::default()).unwrap();
    let state = app_state();
    let app = router_with(Arc::clone(&state), UiConfig::default(), owner.router());
    let get = |uri: &str| {
        let req = Request::get(uri).body(Body::empty()).unwrap();
        let res = app.clone().oneshot(req);
        async move { res.await.unwrap() }
    };
    let status = get("/auth/passkey").await;
    assert_eq!(status.status(), StatusCode::OK);
    let body = status.into_body().collect().await.unwrap().to_bytes();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["signedIn"], false);
    assert_eq!(get("/api/projects").await.status(), StatusCode::OK);
    let otlp = otlp_router(state);
    let req = Request::get("/auth/passkey").body(Body::empty()).unwrap();
    assert_eq!(
        otlp.oneshot(req).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
}
