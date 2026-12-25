//! What a language adapter extracts from one source file, before any cross-file resolution.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum Language {
    Rust,
    Python,
    TypeScript,
    JavaScript,
    Go,
}

/// 1-based, inclusive line range inside a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Span {
    pub start_line: u32,
    pub end_line: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileFacts {
    /// Path relative to the indexed root, `/`-separated.
    pub path: String,
    pub language: Language,
    /// Module path as the language spells it: `crate::api::sessions`, `app.worker`, `src/api/client`.
    pub module: String,
    pub lines: u32,
    pub imports: Vec<Import>,
    pub symbols: Vec<Symbol>,
    /// Declared value sets: enums, literal unions, `as const` lists, typed const blocks.
    #[serde(default)]
    pub domains: Vec<Domain>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Domain {
    pub name: String,
    pub values: Vec<DomainValue>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct DomainValue {
    /// Member name as declared (`Active`); the literal itself for unions and lists.
    pub name: String,
    /// Literal the member stands for (`"active"`, `2`), when written.
    pub literal: Option<String>,
}

impl DomainValue {
    pub fn matches(&self, handled: &str) -> bool {
        self.name == handled || self.literal.as_deref() == Some(handled)
    }
}

/// A branch on one subject expression against literal or member values: `switch`/`match`
/// arms, or an `if`/`else if` chain of equality tests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Discrimination {
    /// Subject as written, whitespace removed.
    pub subject: String,
    /// Enum or namespace the handled values were qualified with (`Status` in `Status::Active`).
    pub domain_hint: Option<String>,
    /// Values with a branch of their own, unqualified, in source order.
    pub handled: Vec<String>,
    pub line: u32,
    pub default: DefaultKind,
}

/// What the catch-all branch (`_`, `default`, final `else`) does. Classified from its text:
/// `throws` for throw/raise/panic/unreachable/bail/`Err(..)`/assert-never style calls,
/// `returns_empty` for an empty body or a bare `return`/`continue`/`break`/`pass` or a return
/// of an empty value (`[]`, `{}`, `null`, `None`, `nil`, `()`, `Ok(())`, `Vec::new()`),
/// `other` for anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum DefaultKind {
    None,
    Throws,
    ReturnsEmpty,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Import {
    /// Imported path as written: `sqlx::PgPool`, `requests`, `./api/client`, `net/http`.
    pub path: String,
    /// Name bound in this file, when it differs from the last path segment.
    pub alias: Option<String>,
    /// Names pulled in by `from x import a, b` / `import { a, b } from "x"` / `use x::{a, b}`.
    pub names: Vec<String>,
    pub line: u32,
    /// Re-exported rather than used: `export * from "x"`, `export { a } from "x"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reexport: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Method,
    Type,
    Interface,
    Constant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub enum Visibility {
    Public,
    Private,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub name: String,
    /// Name qualified within the file: `SessionStore::create`, `Worker.run`, `main`.
    pub local_name: String,
    /// `local_name` of the enclosing type or impl target, for methods.
    pub parent: Option<String>,
    pub signature: String,
    pub params: Vec<Param>,
    pub returns: Option<String>,
    pub doc: Option<String>,
    pub span: Span,
    pub is_async: bool,
    pub visibility: Visibility,
    /// Attributes, decorators and annotations as written, without the sigil:
    /// `tokio::main`, `test`, `app.get("/sessions")`, `router.post`.
    pub attributes: Vec<String>,
    /// Types this one implements or extends (`impl Trait for X`, `class X(Base)`, `implements I`).
    pub implements: Vec<String>,
    pub body: Option<Body>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export_to = "wire.ts"))]
pub struct Param {
    pub name: String,
    pub ty: Option<String>,
    pub default: Option<String>,
}

/// Facts about a function body. Only present for functions and methods with a body.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Body {
    pub calls: Vec<CallSite>,
    /// `if`, `match`/`switch` arms beyond the first, `?:`, `&&`/`||` short circuits.
    pub branches: u32,
    pub loops: u32,
    pub max_loop_depth: u32,
    /// A loop nested in a loop over the same collection (`for a in xs { for b in xs }`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pairwise: bool,
    /// McCabe: 1 + decision points.
    pub cyclomatic: u32,
    /// Places that end the function early (`return`, `?`, `raise`, `throw`).
    pub early_exits: u32,
    /// Closures / lambdas / arrow functions defined inside the body.
    pub closures: u32,
    #[serde(default)]
    pub discriminations: Vec<Discrimination>,
    /// Functions named as values rather than called: callbacks, field initialisers, handlers
    /// bound in markup, default arguments. As written (`handler`, `this.onTick`, `mod.run`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<String>,
}

/// Where a call's argument list is written, and the plain variables in it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CallArgs {
    /// Byte range of the list, parentheses included; of the name itself for a `reference`.
    /// Both 0 when unknown (calls found inside a macro).
    pub start: u32,
    pub end: u32,
    /// Arguments that are a bare variable: `app`, `state` in `limited(app, state, 3)`.
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallSite {
    /// Callee as written, with whitespace removed: `sqlx::query`, `self.store.create`,
    /// `fetch`, `http.Get`, `asyncio.gather`, `tokio::spawn`.
    pub callee: String,
    /// Last segment of `callee`, the name used for resolution: `create`, `fetch`.
    pub name: String,
    /// Receiver expression for method calls: `self.store`, `client`, `db`.
    pub receiver: Option<String>,
    /// String literal arguments in order (unquoted), used for URLs, SQL, topics.
    pub string_args: Vec<String>,
    pub line: u32,
    /// Number of loops enclosing this call inside the function.
    pub loop_depth: u32,
    /// The call result is awaited (`.await`, `await x`, `yield from`).
    pub awaited: bool,
    /// The call sits inside a conditional branch.
    pub conditional: bool,
    /// The call is made inside a closure/lambda passed somewhere (spawned work, callbacks).
    pub in_closure: bool,
    /// Names bound by the statement the call belongs to: `let (a, b) = …`, `const {x} = …`,
    /// `x = …`, `a, err := …`.
    #[serde(default)]
    pub binds: Vec<String>,
    /// Identifiers the whole expression chain around the call reads: receiver, arguments,
    /// captured closure variables, struct literal fields, format arguments.
    #[serde(default)]
    pub uses: Vec<String>,
    /// Subset of `uses` passed as a mutable borrow (`&mut tx`).
    #[serde(default)]
    pub mutates: Vec<String>,
    /// A function named as an argument value (`map(load)`, `spawn(worker)`), not called here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reference: bool,
    /// Inside a loop, every variable the call reads (arguments, receiver) is bound by an
    /// enclosing loop: it works on the current item, not on the whole input.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub per_item: bool,
    /// An argument of a join (`try_join!`, `join!`, `select!`): runs concurrently with its
    /// siblings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub concurrent: bool,
    /// The first argument is a part of a value (`node.left`, `xs[:mid]`): a recursive call
    /// like this descends into a structure rather than repeating the problem.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_part: bool,
    /// Identifiers the conditions of the enclosing branches read (`if job.is_ok()` → `job`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<String>,
    #[serde(default)]
    pub args: CallArgs,
}

impl CallSite {
    /// Written between the parentheses of `outer`. False when either place is unknown.
    pub fn is_inside(&self, outer: &CallSite) -> bool {
        outer.args.start < self.args.start && self.args.end <= outer.args.end
    }
}
