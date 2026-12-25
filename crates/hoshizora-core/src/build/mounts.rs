//! Where an axum router is mounted: the path `.nest("/api/x", router)` puts before every route
//! of `router`, whether that is written in place, held in a variable or returned by a function.

use std::collections::{HashMap, HashSet};

use hoshizora_model::{Body, CallSite, Language};

use super::Ctx;
use super::analysis::is_test_file;
use super::resolve::{callee_segments, resolve_call};

pub(crate) struct Mounts {
    /// Function returning a router → the calls to it outside tests, as `(function, call)`.
    callers: HashMap<usize, Vec<(usize, usize)>>,
    /// Function → the prefixes its router is mounted under.
    known: HashMap<usize, Vec<String>>,
    /// Nests some route went through.
    placed: HashSet<(usize, usize)>,
}

impl Mounts {
    pub fn new(ctx: &mut Ctx) -> Self {
        let names: HashSet<&str> = (0..ctx.fns.len())
            .filter(|&f| returns_router(ctx, f))
            .map(|f| ctx.symbol(f).name.as_str())
            .collect();
        let mut callers: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for f in 0..ctx.fns.len() {
            let Some(body) = mounting_body(ctx, f) else {
                continue;
            };
            for (ci, call) in body.calls.iter().enumerate() {
                if call.reference || !names.contains(call.name.as_str()) {
                    continue;
                }
                if let Some(router) = called_router(ctx, f, call).filter(|&t| t != f) {
                    callers.entry(router).or_default().push((f, ci));
                }
            }
        }
        Self {
            callers,
            known: HashMap::new(),
            placed: HashSet::new(),
        }
    }

    pub fn is_nest(&self, ctx: &Ctx, f: usize, ci: usize) -> bool {
        mounting_body(ctx, f).is_some_and(|b| nest_path(&b.calls[ci]).is_some())
    }

    pub fn placed(&self, f: usize, ci: usize) -> bool {
        self.placed.contains(&(f, ci))
    }

    /// Prefixes of what call `ci` of `f` adds to a router; one empty prefix when nothing
    /// nests it.
    pub fn prefixes(&mut self, ctx: &Ctx, f: usize, ci: usize) -> Vec<String> {
        let Some(body) = mounting_body(ctx, f) else {
            return vec![String::new()];
        };
        let inner = self.within(f, body, ci, &mut HashSet::new());
        let mut out = Vec::new();
        for outer in self.of_function(ctx, f) {
            for p in &inner {
                push(&mut out, format!("{outer}{p}"));
            }
        }
        out
    }

    fn of_function(&mut self, ctx: &Ctx, f: usize) -> Vec<String> {
        if let Some(known) = self.known.get(&f) {
            return known.clone();
        }
        // Stops at routers that build each other.
        self.known.insert(f, Vec::new());
        let mut out = Vec::new();
        for (caller, ci) in self.callers.get(&f).cloned().unwrap_or_default() {
            for p in self.prefixes(ctx, caller, ci) {
                push(&mut out, p);
            }
        }
        if out.is_empty() {
            out.push(String::new());
        }
        self.known.insert(f, out.clone());
        out
    }

    /// Follows a router outwards inside one body: to the call it is an argument of, or through
    /// the variable it is bound to, adding the path of every nest on the way.
    fn within(
        &mut self,
        f: usize,
        body: &Body,
        ci: usize,
        seen: &mut HashSet<usize>,
    ) -> Vec<String> {
        if !seen.insert(ci) {
            return Vec::new();
        }
        let call = &body.calls[ci];
        let calls = || body.calls.iter().enumerate();
        let around = calls()
            .filter(|(_, c)| call.is_inside(c))
            .max_by_key(|(_, c)| c.args.start)
            .map(|(i, _)| i);
        // `(call, whether the router is among its arguments)`; else it is the receiver.
        let next: Vec<(usize, bool)> = match around {
            Some(i) => vec![(i, true)],
            None => calls()
                .filter(|(_, c)| c.line >= call.line)
                .filter_map(|(i, c)| {
                    let argument = call.binds.iter().any(|b| c.args.names.contains(b));
                    let receiver = call
                        .binds
                        .iter()
                        .any(|b| c.receiver.as_deref() == Some(b.as_str()));
                    (argument || receiver).then_some((i, argument))
                })
                .collect(),
        };
        let mut out = Vec::new();
        for (i, argument) in next {
            let path = nest_path(&body.calls[i]).filter(|_| argument);
            if path.is_some() {
                self.placed.insert((f, i));
            }
            for outer in self.within(f, body, i, seen) {
                push(&mut out, format!("{outer}{}", path.unwrap_or_default()));
            }
        }
        // A variable that is nested is also read by calls that mount nothing.
        if out.iter().any(|p| !p.is_empty()) {
            out.retain(|p| !p.is_empty());
        }
        if out.is_empty() {
            out.push(String::new());
        }
        out
    }
}

fn push(list: &mut Vec<String>, prefix: String) {
    if !list.contains(&prefix) {
        list.push(prefix);
    }
}

fn nest_path(call: &CallSite) -> Option<&str> {
    (call.name == "nest")
        .then(|| call.string_args.first())
        .flatten()
        .filter(|p| p.starts_with('/'))
        .map(String::as_str)
}

/// Body of a Rust function outside tests: a test mounts a router to try it, at any path.
fn mounting_body<'a>(ctx: &Ctx<'a>, f: usize) -> Option<&'a Body> {
    let file = &ctx.files[ctx.fns[f].file];
    let sym = ctx.symbol(f);
    let test = is_test_file(&file.path) || sym.attributes.iter().any(|a| a == "cfg(test)");
    (file.language == Language::Rust && !test)
        .then_some(sym.body.as_ref())
        .flatten()
}

/// `-> Router<AppState>`, `-> axum::Router`; of a tuple nobody can tell which router is meant.
fn returns_router(ctx: &Ctx, f: usize) -> bool {
    mounting_body(ctx, f).is_some()
        && ctx.symbol(f).returns.as_deref().is_some_and(|ty| {
            !ty.trim_start().starts_with('(')
                && ty
                    .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                    .any(|w| w.ends_with("Router"))
        })
}

/// The one router function a call names. For `users::router()`, which many modules define, the
/// module decides.
fn called_router(ctx: &mut Ctx, f: usize, call: &CallSite) -> Option<usize> {
    if let [(t, _)] = resolve_call(ctx, f, call).as_slice() {
        return returns_router(ctx, *t).then_some(*t);
    }
    let segments = callee_segments(&call.callee);
    let module = segments.iter().rev().nth(1)?;
    let package = ctx.package_of_file[ctx.fns[f].file];
    let mut named = ctx
        .fn_by_package_name
        .get(&package)?
        .get(&call.name)?
        .iter()
        .copied()
        .filter(|&t| {
            let file = &ctx.files[ctx.fns[t].file];
            returns_router(ctx, t) && file.module.rsplit("::").next() == Some(module.as_str())
        });
    let first = named.next()?;
    named.next().is_none().then_some(first)
}
