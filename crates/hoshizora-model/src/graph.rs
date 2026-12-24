//! The resolved, language-neutral code graph served by the API.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::facts::{DefaultKind, DomainValue, Language, Param, Span, Visibility};

/// Stable node id. Code nodes: `<kind>:<path>[#<local_name>]`, e.g.
/// `fn:crates/api/src/sessions.rs#SessionStore::create`, `file:webui/src/api.ts`,
/// `mod:crates/api`. Synthetic nodes: `route:POST /api/sessions`, `table:sessions`,
/// `host:api.github.com`, `topic:session.spawn`, `ext:sqlx`.
pub type NodeId = String;

pub const GRAPH_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Graph {
    pub meta: GraphMeta,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub states: States,
    /// Calls that resolved to no function although they name project code, sorted by function
    /// then line. Python only: compiled and type-checked languages report these at build time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<UnresolvedCall>,
}

/// A call no project function answers, and what made the call look like project code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct UnresolvedCall {
    pub function: NodeId,
    /// Callee as written: `self.tactics.heard`, `geometry.clamp`, `helper`.
    pub callee: String,
    pub name: String,
    pub line: u32,
    pub scope: UnresolvedScope,
    /// Type or file node the callee was looked up in, for `own`, `field` and `module`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum UnresolvedScope {
    /// `self.name()` on a project class whose hierarchy defines no such method or attribute.
    Own,
    /// `self.field.name()` where the field is named after a project class lacking the method.
    Field,
    /// `module.name()` on an imported project module that defines no such name.
    Module,
    /// No project function has this name; the call could still be a library or local one.
    Name,
}

/// Declared value domains and the branch sites linked to them, plus the table columns SQL
/// writes literals to. All lists are sorted (domains by id, sites by function then line,
/// columns by table then column).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct States {
    pub domains: Vec<StateDomain>,
    pub sites: Vec<StateSite>,
    #[serde(default)]
    pub columns: Vec<StateColumn>,
}

/// A column some statement sets to a quoted literal (`SET status = 'done'`,
/// `INSERT ... VALUES (.., 'queued')`): the values written to it and the statements that
/// compare it against literals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct StateColumn {
    pub table: String,
    pub column: String,
    pub values: Vec<ColumnValue>,
    pub readers: Vec<ColumnReader>,
    /// Ids of declared domains whose members cover every value written.
    pub domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct ColumnValue {
    pub value: String,
    pub writers: Vec<ColumnSite>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct ColumnSite {
    pub function: NodeId,
    pub line: u32,
}

/// One statement testing the column: `WHERE status = 'x'`, `status IN ('a', 'b')`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct ColumnReader {
    pub function: NodeId,
    pub line: u32,
    pub values: Vec<String>,
}

/// Id: `domain:<path>#<name>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct StateDomain {
    pub id: String,
    pub name: String,
    pub file: String,
    pub language: Language,
    pub values: Vec<DomainValue>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct StateSite {
    pub function: NodeId,
    pub line: u32,
    pub subject: String,
    pub domain: String,
    /// Values with a branch, as written (member name or literal).
    pub handled: Vec<String>,
    /// Domain member names no branch covers.
    pub missing: Vec<String>,
    pub default: DefaultKind,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct GraphMeta {
    pub version: u32,
    /// hoshizora version that built the graph; empty for graphs built before it was recorded.
    #[serde(default)]
    pub indexer: String,
    pub root: String,
    pub generated_at: String,
    pub languages: Vec<Language>,
    pub files: u32,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum NodeKind {
    /// A directory-level unit: crate, Python package, npm package, Go package.
    Package,
    File,
    Type,
    Function,
    /// An HTTP route served by the code.
    Route,
    /// A database table or collection.
    Table,
    /// An external network host or base URL.
    Host,
    /// A message topic, queue, channel or protocol message type.
    Topic,
    /// A third-party package the code depends on.
    Dependency,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub qualified_name: String,
    pub language: Option<Language>,
    pub file: Option<String>,
    pub span: Option<Span>,
    /// Containing node: package for files, file for top-level symbols, type for methods.
    pub parent: Option<NodeId>,
    pub function: Option<FunctionInfo>,
    pub effects: Effects,
    pub entrypoint: Option<EntrypointKind>,
    /// Not reachable from any entrypoint and never observed at runtime.
    pub dead: bool,
    pub lines: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct FunctionInfo {
    pub signature: String,
    pub params: Vec<Param>,
    pub returns: Option<String>,
    pub doc: Option<String>,
    pub is_async: bool,
    pub is_method: bool,
    pub visibility: Visibility,
    pub attributes: Vec<String>,
    pub cyclomatic: u32,
    pub branches: u32,
    pub loops: u32,
    pub max_loop_depth: u32,
    /// A loop nested in a loop over the same collection (`for a in xs { for b in xs }`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pairwise: bool,
    pub recursive: bool,
    pub complexity: Complexity,
    pub fan_in: u32,
    pub fan_out: u32,
    /// Per-line data flow of the body's calls, for ordering decisions between statements.
    #[serde(default)]
    pub flows: Vec<Flow>,
}

/// Names the calls on one source line bind, read and mutate. Only lines that await, bind,
/// mutate or act as a barrier are kept; `uses` only for awaited lines.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Flow {
    pub line: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binds: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mutates: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conditional: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    /// A call whose position relative to other I/O is the point: transaction and lock
    /// boundaries, channel sends, flushes.
    pub barrier: bool,
    /// Already concurrent with its siblings: an argument of `try_join!` and the like.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub concurrent: bool,
    /// Identifiers the conditions of the enclosing branches read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<String>,
}

/// Heuristic asymptotic estimate. `basis` says why, so nobody mistakes it for a proof.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Complexity {
    /// `O(1)`, `O(n)`, `O(n^2)`, `O(n log n)`, `O(2^n)`, `unknown`.
    pub time: String,
    pub space: String,
    pub basis: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum EntrypointKind {
    Main,
    HttpHandler,
    UiHandler,
    Cli,
    Job,
    Test,
    /// Public API of a library package.
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum EffectKind {
    /// Outgoing network request.
    Network,
    DbRead,
    DbWrite,
    /// Removes rows: `DELETE FROM t`, ORM `delete`/`remove`.
    DbDelete,
    FsRead,
    FsWrite,
    /// Starts an OS process.
    Process,
    /// Starts concurrent work: task/thread/goroutine spawn, parallel iterators, gather.
    Spawn,
    /// Joins concurrent work: join handles, `Promise.all`, `WaitGroup.Wait`.
    Join,
    /// Acquires a lock or semaphore.
    Lock,
    Publish,
    Subscribe,
    Sleep,
    /// Blocking call inside async code.
    Blocking,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Effects {
    /// Effects caused by calls written directly in this node.
    pub direct: Vec<Effect>,
    /// Every effect kind reachable through callees, including direct ones.
    pub transitive: Vec<EffectKind>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Effect {
    pub kind: EffectKind,
    /// Table, host, path, topic or command when known.
    pub target: Option<String>,
    /// Callee that triggered it, as written.
    pub via: String,
    pub line: u32,
    pub loop_depth: u32,
    pub awaited: bool,
    /// Effect pack rule id that matched, e.g. `rust.sqlx.query`.
    pub rule: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum EdgeKind {
    Contains,
    Calls,
    Imports,
    /// Caller starts the callee concurrently.
    Spawns,
    Implements,
    /// Client call → route it hits.
    Requests,
    /// Route → handler function.
    Handles,
    Reads,
    Writes,
    Publishes,
    Subscribes,
    /// Code → third-party dependency it uses.
    Uses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum Confidence {
    /// Resolved through an import or a qualified path.
    Exact,
    /// Matched by name within scope; several targets may share the name.
    Name,
    /// Pattern or string match (URLs, SQL, topics).
    Heuristic,
    /// Seen in runtime traces.
    Observed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub line: Option<u32>,
    pub loop_depth: u32,
    pub conditional: bool,
    pub awaited: bool,
    pub attrs: BTreeMap<String, String>,
}

impl Edge {
    pub fn new(
        from: impl Into<NodeId>,
        to: impl Into<NodeId>,
        kind: EdgeKind,
        confidence: Confidence,
    ) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind,
            confidence,
            line: None,
            loop_depth: 0,
            conditional: false,
            awaited: false,
            attrs: BTreeMap::new(),
        }
    }
}
