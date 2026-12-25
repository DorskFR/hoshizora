//! What changed between two graphs of the same repo: functions, entrypoint effects, tables,
//! insights and impact. Nothing here compares line numbers, which shift with every edit.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use hoshizora_model::{
    EdgeKind, EffectKind, EntrypointKind, Insight, Language, Node, NodeKind, StateColumn,
    StateSite, UnresolvedScope,
};
use serde::{Deserialize, Serialize};

use crate::index::{DEFAULT_FLOW_KINDS, Index, InsightOptions};

pub const IMPACT_CAP: usize = 10;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffReport {
    pub functions: FunctionDelta,
    pub entrypoint_effect_delta: Vec<EffectDelta>,
    pub tests_effect_delta: Vec<EffectDelta>,
    pub tables_touched: BTreeMap<String, TableContext>,
    pub insights: InsightDelta,
    pub impact: BTreeMap<String, ImpactSummary>,
    #[serde(default)]
    pub states: StatesDelta,
    /// Calls the change left pointing at nothing.
    #[serde(default)]
    pub dangling: Vec<DanglingCall>,
    /// Merge conflict markers (`<<<<<<<`, `=======`, `>>>>>>>` lines) new in head.
    #[serde(default)]
    pub conflict_markers: Vec<FileLine>,
    /// Changed function → its direct non-test callers outside the change, uncapped.
    #[serde(default)]
    pub callers: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLine {
    pub file: String,
    pub line: u32,
}

/// A head call that names project code no function answers, introduced by the change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DanglingCall {
    pub function: String,
    pub callee: String,
    pub line: u32,
    pub reason: DanglingReason,
    /// Type or file the callee was expected in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Base function the same call reached before it was removed or renamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DanglingReason {
    /// A new call to a method or module function that does not exist.
    Missing,
    /// The function this call reached in base is gone from head.
    Removed,
}

/// Value domains whose members changed, and the branch sites that do not follow.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatesDelta {
    pub domains: Vec<DomainDelta>,
    /// Sites in added or modified functions with missing values and a catch-all that swallows
    /// them (same rule as the `unhandled_values` insight).
    pub silent_defaults: Vec<StateSite>,
    #[serde(default)]
    pub columns: Vec<ColumnDelta>,
}

/// A table column whose set of literal values written changed, matched by `table.column`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnDelta {
    pub table: String,
    pub column: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Statements comparing the column against literals, and branch sites on a domain linked
    /// to it, that have no case for an added value.
    pub unhandled: Vec<UnhandledReader>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnhandledReader {
    pub function: String,
    pub line: u32,
    /// Added values the reader does not mention.
    pub values: Vec<String>,
}

/// Domains are matched by name within a language family; same-named domains are merged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomainDelta {
    pub domain: String,
    pub language: Language,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Every site in head linked to the domain that handles none of the added values it
    /// lists, anywhere in the repo.
    pub unhandled: Vec<UnhandledSite>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnhandledSite {
    #[serde(flatten)]
    pub site: StateSite,
    /// Added values this site has no branch for.
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FunctionDelta {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Same id in both graphs, different body text.
    pub modified: Vec<String>,
    pub moved: Vec<Moved>,
}

/// A removed and an added function with the same body, or the same name when that pairing
/// is unambiguous; `modified` is set for the latter when the body changed too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Moved {
    pub from: String,
    pub to: String,
    pub modified: bool,
}

/// Effects reachable from an entrypoint, as `kind` or `kind:target`, before and after.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectDelta {
    pub entrypoint: String,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableContext {
    pub db_read: Vec<String>,
    pub db_write: Vec<String>,
    #[serde(default)]
    pub db_delete: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct InsightDelta {
    pub new: Vec<Insight>,
    pub resolved: Vec<Insight>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImpactSummary {
    pub entrypoints: Vec<ImpactEntry>,
    /// User-facing entrypoints past the cap; tests and library exports are never counted.
    pub omitted: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpactEntry {
    pub node: String,
    pub kind: String,
    /// Shortest flow path from the entrypoint to the changed function.
    pub path: Vec<String>,
}

/// Refuses two graphs of one directory that is still there. Function bodies are read from the
/// recorded root, which holds one revision: both sides would show the same text.
pub fn check_roots(base: &Index, head: &Index) -> anyhow::Result<()> {
    let root = &base.graph.meta.root;
    anyhow::ensure!(
        *root != head.graph.meta.root || !Path::new(root).exists(),
        "both graphs were built from {root}, which holds only one of the two revisions; \
         index each revision in a directory of its own (`git worktree add`)"
    );
    Ok(())
}

pub fn diff(base: &Index, head: &Index) -> DiffReport {
    let mut base_src = Sources::new(&base.graph.meta.root);
    let mut head_src = Sources::new(&head.graph.meta.root);
    let base_fns: BTreeMap<&str, &Node> = functions(base);
    let head_fns: BTreeMap<&str, &Node> = functions(head);

    let mut added: Vec<&str> = head_fns
        .keys()
        .copied()
        .filter(|id| !base_fns.contains_key(id))
        .collect();
    let mut removed: Vec<&str> = base_fns
        .keys()
        .copied()
        .filter(|id| !head_fns.contains_key(id))
        .collect();
    let mut modified: Vec<String> = Vec::new();
    for (id, h) in &head_fns {
        let Some(b) = base_fns.get(id) else { continue };
        if !same_body(base_src.body(b), head_src.body(h), b, h) {
            modified.push((*id).to_owned());
        }
    }

    let moved = pair_moved(
        &mut removed,
        &mut added,
        &base_fns,
        &head_fns,
        &mut base_src,
        &mut head_src,
    );
    let moved_from_to: HashMap<&str, &str> = moved
        .iter()
        .map(|m| (m.from.as_str(), m.to.as_str()))
        .collect();
    let moved_to_from: HashMap<&str, &str> = moved
        .iter()
        .map(|m| (m.to.as_str(), m.from.as_str()))
        .collect();

    let mut changed: Vec<String> = added.iter().map(|s| (*s).to_owned()).collect();
    changed.extend(modified.iter().cloned());
    changed.extend(moved.iter().filter(|m| m.modified).map(|m| m.to.clone()));
    changed.sort();
    changed.dedup();

    let (entrypoint_effect_delta, tests_effect_delta) =
        effect_deltas(base, head, &moved_from_to, &moved_to_from);
    let tables_touched = tables(head, &head_fns, &changed);
    let insights = insight_delta(base, head, &moved_from_to);
    let impact = changed
        .iter()
        .map(|id| (id.clone(), impact_of(head, id)))
        .collect();
    let states = states_delta(base, head, &changed);
    let dangling = dangling(base, head, &moved_to_from, &mut head_src);
    let conflict_markers = conflict_markers(base, head);

    let mut report = DiffReport {
        functions: FunctionDelta {
            added: added.into_iter().map(str::to_owned).collect(),
            removed: removed.into_iter().map(str::to_owned).collect(),
            modified,
            moved,
        },
        entrypoint_effect_delta,
        tests_effect_delta,
        tables_touched,
        insights,
        impact,
        states,
        dangling,
        conflict_markers,
        callers: BTreeMap::new(),
    };
    report.callers = callers(head, &report);
    report
}

fn marker_lines(text: &str) -> Vec<u32> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| {
            l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> ") || l.trim_end() == "======="
        })
        .map(|(i, _)| i as u32 + 1)
        .collect()
}

/// Marker lines in head files that have more of them than the same file in base, so a
/// document quoting a marker is not reported on every change.
fn conflict_markers(base: &Index, head: &Index) -> Vec<FileLine> {
    let read = |index: &Index, file: &str| {
        std::fs::read_to_string(Path::new(&index.graph.meta.root).join(file)).ok()
    };
    let mut out = Vec::new();
    for n in &head.graph.nodes {
        let (NodeKind::File, Some(file)) = (n.kind, n.file.as_deref()) else {
            continue;
        };
        let Some(text) = read(head, file) else {
            continue;
        };
        let lines = marker_lines(&text);
        if lines.is_empty() {
            continue;
        }
        let before = read(base, file).map_or(0, |t| marker_lines(&t).len());
        if lines.len() > before {
            out.extend(lines.into_iter().map(|line| FileLine {
                file: file.to_owned(),
                line,
            }));
        }
    }
    out
}

/// The head file of a base function still defines it by name: the parser lost it (a syntax
/// error, conflict markers), the code did not.
fn still_defined(src: &mut Sources, base_fn: &Node) -> bool {
    let Some(file) = base_fn.file.as_deref() else {
        return false;
    };
    let pattern = format!("def {}(", base_fn.name);
    src.text(file)
        .is_some_and(|lines| lines.iter().any(|l| l.trim_start().contains(&pattern)))
}

fn is_call(kind: EdgeKind) -> bool {
    matches!(kind, EdgeKind::Calls | EdgeKind::Spawns)
}

/// Head calls that resolve to nothing: those whose base target is gone, and new calls of a
/// confident form (`self.method`, `self.field.method`, `module.function`). A call that was
/// already unresolved in base, or whose base target still exists, is not the change's doing.
fn dangling(
    base: &Index,
    head: &Index,
    moved_to_from: &HashMap<&str, &str>,
    head_src: &mut Sources,
) -> Vec<DanglingCall> {
    let before: HashSet<(&str, &str)> = base
        .graph
        .unresolved
        .iter()
        .map(|u| (u.function.as_str(), u.callee.as_str()))
        .collect();
    let mut out: Vec<DanglingCall> = Vec::new();
    for u in &head.graph.unresolved {
        if head.idx(&u.function).is_some_and(|i| head.is_test(i)) {
            continue;
        }
        let caller = moved_to_from
            .get(u.function.as_str())
            .copied()
            .unwrap_or(u.function.as_str());
        let mut gone = None;
        let mut still_there = false;
        if let Some(bi) = base.idx(caller) {
            for &ei in &base.outgoing[bi] {
                let edge = &base.graph.edges[ei];
                if !is_call(edge.kind) || base.node(&edge.to).is_none_or(|n| n.name != u.name) {
                    continue;
                }
                if head.idx(&edge.to).is_some()
                    || base
                        .node(&edge.to)
                        .is_some_and(|n| still_defined(head_src, n))
                {
                    still_there = true;
                } else {
                    gone.get_or_insert_with(|| edge.to.clone());
                }
            }
        }
        let reason = match (&gone, u.scope) {
            _ if still_there => continue,
            (Some(_), _) => DanglingReason::Removed,
            (None, UnresolvedScope::Name) => continue,
            (None, _) if before.contains(&(caller, u.callee.as_str())) => continue,
            (None, _) => DanglingReason::Missing,
        };
        if out
            .iter()
            .any(|d| d.function == u.function && d.callee == u.callee)
        {
            continue;
        }
        let owner = u.owner.clone().or_else(|| {
            let parent = base.node(gone.as_deref()?)?.parent.as_deref()?;
            head.idx(parent).map(|_| parent.to_owned())
        });
        out.push(DanglingCall {
            function: u.function.clone(),
            callee: u.callee.clone(),
            line: u.line,
            reason,
            owner,
            was: gone,
        });
    }
    out
}

/// Direct callers of each changed function outside the change and outside tests, uncapped.
pub fn callers(head: &Index, report: &DiffReport) -> BTreeMap<String, Vec<String>> {
    let changed = changed_set(report);
    let mut out = BTreeMap::new();
    for id in &changed {
        let Some(i) = head.idx(id) else { continue };
        let mut list: Vec<String> = head.incoming[i]
            .iter()
            .map(|&ei| &head.graph.edges[ei])
            .filter(|e| DEFAULT_FLOW_KINDS.contains(&e.kind))
            .filter_map(|e| head.idx(&e.from))
            .filter(|&c| head.graph.nodes[c].kind == NodeKind::Function && !head.is_test(c))
            .map(|c| head.graph.nodes[c].id.clone())
            .filter(|c| !changed.contains(c))
            .collect();
        list.sort();
        list.dedup();
        if !list.is_empty() {
            out.insert(id.clone(), list);
        }
    }
    out
}

/// Functions a changed function calls at a call site the change introduced or rewrote: no
/// base edge to that callee, or the call's line is not in the base body.
pub fn callees(base: &Index, head: &Index, report: &DiffReport) -> BTreeMap<String, Vec<String>> {
    let changed = changed_set(report);
    let to_base: HashMap<&str, &str> = report
        .functions
        .moved
        .iter()
        .map(|m| (m.to.as_str(), m.from.as_str()))
        .collect();
    let mut base_src = Sources::new(&base.graph.meta.root);
    let mut head_src = Sources::new(&head.graph.meta.root);
    let mut out = BTreeMap::new();
    for id in &changed {
        let Some(hi) = head.idx(id) else { continue };
        let old = to_base.get(id.as_str()).copied().unwrap_or(id.as_str());
        let base_node = base.idx(old);
        let base_targets: HashSet<&str> = base_node
            .map(|bi| {
                base.outgoing[bi]
                    .iter()
                    .map(|&ei| &base.graph.edges[ei])
                    .filter(|e| DEFAULT_FLOW_KINDS.contains(&e.kind))
                    .map(|e| e.to.as_str())
                    .collect()
            })
            .unwrap_or_default();
        let base_lines: HashSet<String> = base_node
            .and_then(|bi| base_src.body(&base.graph.nodes[bi]))
            .map(|b| b.lines().map(normalise).collect())
            .unwrap_or_default();
        let head_node = &head.graph.nodes[hi];
        let head_lines: Vec<String> = head_src
            .body(head_node)
            .map(|b| b.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        let start = head_node.span.map_or(1, |s| s.start_line.max(1));
        let mut list: Vec<String> = Vec::new();
        for &ei in &head.outgoing[hi] {
            let e = &head.graph.edges[ei];
            if !DEFAULT_FLOW_KINDS.contains(&e.kind) || changed.contains(&e.to) || e.to == *id {
                continue;
            }
            let Some(t) = head.idx(&e.to) else { continue };
            if head.graph.nodes[t].kind != NodeKind::Function || head.is_test(t) {
                continue;
            }
            let target_in_base = to_base.get(e.to.as_str()).copied().unwrap_or(&e.to);
            let rewritten = e
                .line
                .and_then(|l| head_lines.get(l.checked_sub(start)? as usize))
                .is_some_and(|line| !base_lines.contains(&normalise(line)));
            if !base_targets.contains(target_in_base) || rewritten {
                list.push(e.to.clone());
            }
        }
        list.sort();
        list.dedup();
        if !list.is_empty() {
            out.insert(id.clone(), list);
        }
    }
    out
}

fn changed_set(report: &DiffReport) -> HashSet<String> {
    report
        .functions
        .added
        .iter()
        .chain(&report.functions.modified)
        .chain(
            report
                .functions
                .moved
                .iter()
                .filter(|m| m.modified)
                .map(|m| &m.to),
        )
        .cloned()
        .collect()
}

fn family(language: Language) -> &'static str {
    match language {
        Language::TypeScript | Language::JavaScript => "typescript",
        Language::Rust => "rust",
        Language::Python => "python",
        Language::Go => "go",
    }
}

/// Member names across every same-named domain, and the ids merged.
type MergedDomain<'a> = (Language, BTreeSet<&'a str>, Vec<&'a str>);

/// `(family, name)` → merged domain.
fn domain_values(index: &Index) -> BTreeMap<(&str, &str), MergedDomain<'_>> {
    let mut out: BTreeMap<(&str, &str), MergedDomain<'_>> = BTreeMap::new();
    for d in &index.graph.states.domains {
        let entry = out
            .entry((family(d.language), d.name.as_str()))
            .or_insert_with(|| (d.language, BTreeSet::new(), Vec::new()));
        entry.1.extend(d.values.iter().map(|v| v.name.as_str()));
        entry.2.push(d.id.as_str());
    }
    out
}

fn states_delta(base: &Index, head: &Index, changed: &[String]) -> StatesDelta {
    let before = domain_values(base);
    let after = domain_values(head);
    let empty = BTreeSet::new();
    let mut domains = Vec::new();
    for (key, (language, values, ids)) in &after {
        let old = before.get(key).map_or(&empty, |(_, v, _)| v);
        let added: Vec<String> = values.difference(old).map(|v| (*v).to_owned()).collect();
        let removed: Vec<String> = old.difference(values).map(|v| (*v).to_owned()).collect();
        if added.is_empty() && removed.is_empty() {
            continue;
        }
        let literal_of = |name: &str| -> Vec<&str> {
            head.graph
                .states
                .domains
                .iter()
                .filter(|d| ids.contains(&d.id.as_str()))
                .flat_map(|d| d.values.iter())
                .filter(|v| v.name == name)
                .filter_map(|v| v.literal.as_deref())
                .collect()
        };
        let unhandled = head
            .graph
            .states
            .sites
            .iter()
            .filter(|s| ids.contains(&s.domain.as_str()))
            .filter(|s| !head.idx(&s.function).is_some_and(|i| head.is_test(i)))
            .filter_map(|s| {
                let values: Vec<String> = added
                    .iter()
                    .filter(|a| {
                        !s.handled
                            .iter()
                            .any(|h| h == *a || literal_of(a).contains(&h.as_str()))
                    })
                    .cloned()
                    .collect();
                (!values.is_empty()).then(|| UnhandledSite {
                    site: s.clone(),
                    values,
                })
            })
            .collect();
        domains.push(DomainDelta {
            domain: key.1.to_owned(),
            language: *language,
            added,
            removed,
            unhandled,
        });
    }
    for (key, (language, values, _)) in &before {
        if after.contains_key(key) {
            continue;
        }
        domains.push(DomainDelta {
            domain: key.1.to_owned(),
            language: *language,
            added: Vec::new(),
            removed: values.iter().map(|v| (*v).to_owned()).collect(),
            unhandled: Vec::new(),
        });
    }
    domains.sort_by(|a, b| (family(a.language), &a.domain).cmp(&(family(b.language), &b.domain)));
    let silent_defaults = head
        .graph
        .states
        .sites
        .iter()
        .filter(|s| changed.binary_search(&s.function).is_ok() && head.silent_site(s))
        .cloned()
        .collect();
    StatesDelta {
        domains,
        silent_defaults,
        columns: column_deltas(base, head),
    }
}

fn column_values(index: &Index) -> BTreeMap<(&str, &str), (BTreeSet<&str>, &StateColumn)> {
    index
        .graph
        .states
        .columns
        .iter()
        .map(|c| {
            (
                (c.table.as_str(), c.column.as_str()),
                (c.values.iter().map(|v| v.value.as_str()).collect(), c),
            )
        })
        .collect()
}

fn column_deltas(base: &Index, head: &Index) -> Vec<ColumnDelta> {
    let before = column_values(base);
    let after = column_values(head);
    let empty = BTreeSet::new();
    let mut out = Vec::new();
    for (key, (values, column)) in &after {
        let old = before.get(key).map_or(&empty, |(v, _)| v);
        let added: Vec<String> = values.difference(old).map(|v| (*v).to_owned()).collect();
        let removed: Vec<String> = old.difference(values).map(|v| (*v).to_owned()).collect();
        if added.is_empty() && removed.is_empty() {
            continue;
        }
        let not_test = |function: &str| !head.idx(function).is_some_and(|i| head.is_test(i));
        let mut unhandled: Vec<UnhandledReader> = column
            .readers
            .iter()
            .filter(|r| not_test(&r.function))
            .filter_map(|r| {
                let values: Vec<String> = added
                    .iter()
                    .filter(|a| !r.values.contains(a))
                    .cloned()
                    .collect();
                (!values.is_empty()).then(|| UnhandledReader {
                    function: r.function.clone(),
                    line: r.line,
                    values,
                })
            })
            .collect();
        for domain in head
            .graph
            .states
            .domains
            .iter()
            .filter(|d| column.domains.contains(&d.id))
        {
            let names_of = |value: &str| -> Vec<&str> {
                domain
                    .values
                    .iter()
                    .filter(|m| {
                        m.literal.as_deref() == Some(value) || m.name.eq_ignore_ascii_case(value)
                    })
                    .map(|m| m.name.as_str())
                    .collect()
            };
            for site in head
                .graph
                .states
                .sites
                .iter()
                .filter(|s| s.domain == domain.id && not_test(&s.function))
            {
                let values: Vec<String> = added
                    .iter()
                    .filter(|a| {
                        !site
                            .handled
                            .iter()
                            .any(|h| h == *a || names_of(a).contains(&h.as_str()))
                    })
                    .cloned()
                    .collect();
                if !values.is_empty() {
                    unhandled.push(UnhandledReader {
                        function: site.function.clone(),
                        line: site.line,
                        values,
                    });
                }
            }
        }
        unhandled.sort_by(|a, b| (&a.function, a.line).cmp(&(&b.function, b.line)));
        unhandled.dedup_by(|a, b| a.function == b.function && a.line == b.line);
        out.push(ColumnDelta {
            table: key.0.to_owned(),
            column: key.1.to_owned(),
            added,
            removed,
            unhandled,
        });
    }
    for (key, (values, _)) in &before {
        if after.contains_key(key) {
            continue;
        }
        out.push(ColumnDelta {
            table: key.0.to_owned(),
            column: key.1.to_owned(),
            added: Vec::new(),
            removed: values.iter().map(|v| (*v).to_owned()).collect(),
            unhandled: Vec::new(),
        });
    }
    out.sort_by(|a, b| (&a.table, &a.column).cmp(&(&b.table, &b.column)));
    out
}

fn functions(index: &Index) -> BTreeMap<&str, &Node> {
    index
        .graph
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
        .map(|n| (n.id.as_str(), n))
        .collect()
}

/// Source lines per file, read lazily from the graph's recorded root.
struct Sources<'a> {
    root: &'a Path,
    files: HashMap<String, Option<Vec<String>>>,
}

impl<'a> Sources<'a> {
    fn new(root: &'a str) -> Self {
        Self {
            root: Path::new(root),
            files: HashMap::new(),
        }
    }

    fn text(&mut self, file: &str) -> Option<&Vec<String>> {
        self.files
            .entry(file.to_owned())
            .or_insert_with(|| {
                std::fs::read_to_string(self.root.join(file))
                    .ok()
                    .map(|s| s.lines().map(str::to_owned).collect())
            })
            .as_ref()
    }

    fn body(&mut self, n: &Node) -> Option<String> {
        let span = n.span?;
        let lines = self.text(n.file.as_deref()?)?;
        let start = (span.start_line.max(1) - 1) as usize;
        let end = (span.end_line as usize).min(lines.len());
        (start < end).then(|| lines[start..end].join("\n"))
    }
}

/// Bodies compared as text; without sources (graph files whose root is gone) the signature,
/// length and direct effects stand in.
fn same_body(a: Option<String>, b: Option<String>, an: &Node, bn: &Node) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        _ => fingerprint(an) == fingerprint(bn),
    }
}

fn fingerprint(n: &Node) -> String {
    let effects: Vec<String> = n
        .effects
        .direct
        .iter()
        .map(|e| format!("{}|{}", effect_label(e.kind, e.target.as_deref()), e.via))
        .collect();
    format!(
        "{}|{}|{}",
        n.function.as_ref().map_or("", |f| f.signature.as_str()),
        n.lines,
        effects.join(";")
    )
}

fn normalise(body: &str) -> String {
    body.chars().filter(|c| !c.is_whitespace()).collect()
}

fn pair_moved(
    removed: &mut Vec<&str>,
    added: &mut Vec<&str>,
    base_fns: &BTreeMap<&str, &Node>,
    head_fns: &BTreeMap<&str, &Node>,
    base_src: &mut Sources,
    head_src: &mut Sources,
) -> Vec<Moved> {
    let mut moved = Vec::new();
    let mut by_body: HashMap<String, Vec<&str>> = HashMap::new();
    for id in added.iter() {
        if let Some(b) = head_src.body(head_fns[id]) {
            by_body.entry(normalise(&b)).or_default().push(id);
        }
    }
    let mut taken: HashSet<&str> = HashSet::new();
    let mut still_removed = Vec::new();
    for id in removed.iter() {
        let candidates = base_src
            .body(base_fns[id])
            .and_then(|b| by_body.get(&normalise(&b)))
            .map(|v| {
                v.iter()
                    .copied()
                    .filter(|c| !taken.contains(c))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let name = &base_fns[id].name;
        let pick = match candidates.as_slice() {
            [] => None,
            [one] => Some(*one),
            many => many
                .iter()
                .copied()
                .find(|c| &head_fns[c].name == name)
                .or(Some(many[0])),
        };
        match pick {
            Some(to) => {
                taken.insert(to);
                moved.push(Moved {
                    from: (*id).to_owned(),
                    to: to.to_owned(),
                    modified: false,
                });
            }
            None => still_removed.push(*id),
        }
    }
    added.retain(|id| !taken.contains(id));
    *removed = still_removed;

    let mut added_by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for id in added.iter() {
        added_by_name
            .entry(head_fns[id].name.as_str())
            .or_default()
            .push(id);
    }
    let mut removed_by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for id in removed.iter() {
        removed_by_name
            .entry(base_fns[id].name.as_str())
            .or_default()
            .push(id);
    }
    let mut taken: HashSet<&str> = HashSet::new();
    let mut still_removed = Vec::new();
    for id in removed.iter() {
        let name = base_fns[id].name.as_str();
        let same_name = added_by_name.get(name).map(Vec::as_slice);
        match (removed_by_name[name].as_slice(), same_name) {
            ([_], Some(&[to])) => {
                taken.insert(to);
                moved.push(Moved {
                    from: (*id).to_owned(),
                    to: to.to_owned(),
                    modified: true,
                });
            }
            _ => still_removed.push(*id),
        }
    }
    added.retain(|id| !taken.contains(id));
    *removed = still_removed;
    moved.sort_by(|a, b| a.from.cmp(&b.from));
    moved
}

fn effect_label(kind: EffectKind, target: Option<&str>) -> String {
    let kind = serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    match target {
        Some(t) if !t.is_empty() => format!("{kind}:{t}"),
        _ => kind,
    }
}

/// Direct effects of everything reachable from `start` over flow edges.
fn reachable_effects(index: &Index, start: usize) -> BTreeSet<String> {
    let mut seen = vec![false; index.graph.nodes.len()];
    seen[start] = true;
    let mut stack = vec![start];
    let mut out = BTreeSet::new();
    while let Some(i) = stack.pop() {
        for e in &index.graph.nodes[i].effects.direct {
            out.insert(effect_label(e.kind, e.target.as_deref()));
        }
        for &ei in &index.outgoing[i] {
            let edge = &index.graph.edges[ei];
            if !DEFAULT_FLOW_KINDS.contains(&edge.kind) {
                continue;
            }
            if let Some(t) = index.idx(&edge.to)
                && !seen[t]
            {
                seen[t] = true;
                stack.push(t);
            }
        }
    }
    out
}

fn is_entrypoint(n: &Node) -> bool {
    n.entrypoint.is_some() || n.kind == NodeKind::Route
}

fn effect_deltas(
    base: &Index,
    head: &Index,
    moved_from_to: &HashMap<&str, &str>,
    moved_to_from: &HashMap<&str, &str>,
) -> (Vec<EffectDelta>, Vec<EffectDelta>) {
    let mut entrypoints = Vec::new();
    let mut tests = Vec::new();
    let mut push = |index: &Index, i: usize, delta: EffectDelta| {
        if index.is_test(i) {
            tests.push(delta);
        } else {
            entrypoints.push(delta);
        }
    };
    for (hi, n) in head.graph.nodes.iter().enumerate() {
        if !is_entrypoint(n) {
            continue;
        }
        let base_id = moved_to_from
            .get(n.id.as_str())
            .copied()
            .unwrap_or(n.id.as_str());
        let after = reachable_effects(head, hi);
        let before = base
            .idx(base_id)
            .map(|bi| reachable_effects(base, bi))
            .unwrap_or_default();
        if after != before {
            push(
                head,
                hi,
                EffectDelta {
                    entrypoint: n.id.clone(),
                    added: after.difference(&before).cloned().collect(),
                    removed: before.difference(&after).cloned().collect(),
                },
            );
        }
    }
    for (bi, n) in base.graph.nodes.iter().enumerate() {
        if !is_entrypoint(n)
            || head.idx(&n.id).is_some()
            || moved_from_to.contains_key(n.id.as_str())
        {
            continue;
        }
        let before = reachable_effects(base, bi);
        if !before.is_empty() {
            push(
                base,
                bi,
                EffectDelta {
                    entrypoint: n.id.clone(),
                    added: Vec::new(),
                    removed: before.into_iter().collect(),
                },
            );
        }
    }
    entrypoints.sort_by(|a, b| a.entrypoint.cmp(&b.entrypoint));
    tests.sort_by(|a, b| a.entrypoint.cmp(&b.entrypoint));
    (entrypoints, tests)
}

fn table_targets(n: &Node, kind: EffectKind) -> impl Iterator<Item = &str> {
    n.effects
        .direct
        .iter()
        .filter(move |e| e.kind == kind)
        .filter_map(|e| e.target.as_deref())
        .flat_map(|t| t.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

fn tables(
    head: &Index,
    head_fns: &BTreeMap<&str, &Node>,
    changed: &[String],
) -> BTreeMap<String, TableContext> {
    let mut out: BTreeMap<String, TableContext> = BTreeMap::new();
    for id in changed {
        let Some(n) = head_fns.get(id.as_str()) else {
            continue;
        };
        for kind in [
            EffectKind::DbRead,
            EffectKind::DbWrite,
            EffectKind::DbDelete,
        ] {
            for t in table_targets(n, kind) {
                out.entry(t.to_owned()).or_default();
            }
        }
    }
    for n in head
        .graph
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Function)
    {
        for t in table_targets(n, EffectKind::DbRead) {
            if let Some(ctx) = out.get_mut(t) {
                ctx.db_read.push(n.id.clone());
            }
        }
        for t in table_targets(n, EffectKind::DbWrite) {
            if let Some(ctx) = out.get_mut(t) {
                ctx.db_write.push(n.id.clone());
            }
        }
        for t in table_targets(n, EffectKind::DbDelete) {
            if let Some(ctx) = out.get_mut(t) {
                ctx.db_delete.push(n.id.clone());
            }
        }
    }
    for ctx in out.values_mut() {
        for list in [&mut ctx.db_read, &mut ctx.db_write, &mut ctx.db_delete] {
            list.sort();
            list.dedup();
        }
    }
    out
}

fn strip_line_suffix(s: &str) -> &str {
    match s.rsplit_once(':') {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head,
        _ => s,
    }
}

fn strip_line_words(s: &str) -> String {
    let mut out = Vec::new();
    let mut words = s.split(' ').peekable();
    while let Some(w) = words.next() {
        if w == "line"
            && words
                .peek()
                .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
        {
            words.next();
            continue;
        }
        out.push(w);
    }
    out.join(" ")
}

/// Identity of an insight without its line numbers, with moved functions mapped to their
/// head id so a relocated finding is neither new nor resolved.
fn insight_key(i: &Insight, rename: &HashMap<&str, &str>) -> String {
    let node = |n: &str| rename.get(n).copied().unwrap_or(n).to_owned();
    match i {
        Insight::IoInLoop {
            node: n, effect, ..
        } => format!("io_in_loop|{}|{effect}", node(n)),
        Insight::Parallelisable {
            node: n, children, ..
        } => format!(
            "parallelisable|{}|{}",
            node(n),
            children
                .iter()
                .map(|c| strip_line_suffix(c))
                .collect::<Vec<_>>()
                .join(",")
        ),
        Insight::Inefficient {
            node: n,
            complexity,
            reasons,
            ..
        } => format!(
            "inefficient|{}|{complexity}|{}",
            node(n),
            reasons
                .iter()
                .map(|r| strip_line_words(r))
                .collect::<Vec<_>>()
                .join(";")
        ),
        Insight::HotPath { node: n, .. } => format!("hot_path|{}", node(n)),
        Insight::Waiting { node: n, on, .. } => format!("waiting|{}|{}", node(n), on.join(",")),
        Insight::NeverObserved { node: n } => format!("never_observed|{}", node(n)),
        Insight::UnhandledValues {
            node: n,
            domain,
            missing,
            ..
        } => format!(
            "unhandled_values|{}|{domain}|{}",
            node(n),
            missing.join(",")
        ),
        Insight::ReadThenWrite {
            node: n,
            table,
            write,
            ..
        } => format!("read_then_write|{}|{table}|{write}", node(n)),
    }
}

const CHANGE_INSIGHTS: InsightOptions = InsightOptions {
    include_tests: false,
    unhandled_values: true,
};

fn insight_delta(base: &Index, head: &Index, moved_from_to: &HashMap<&str, &str>) -> InsightDelta {
    let none = HashMap::new();
    let base_keys: HashMap<String, Insight> = base
        .static_insights_with(CHANGE_INSIGHTS)
        .into_iter()
        .map(|i| (insight_key(&i, moved_from_to), i))
        .collect();
    let head_keys: HashMap<String, Insight> = head
        .static_insights_with(CHANGE_INSIGHTS)
        .into_iter()
        .map(|i| (insight_key(&i, &none), i))
        .collect();
    let mut new: Vec<(&String, &Insight)> = head_keys
        .iter()
        .filter(|(k, _)| !base_keys.contains_key(*k))
        .collect();
    let mut resolved: Vec<(&String, &Insight)> = base_keys
        .iter()
        .filter(|(k, _)| !head_keys.contains_key(*k))
        .collect();
    new.sort_by(|a, b| a.0.cmp(b.0));
    resolved.sort_by(|a, b| a.0.cmp(b.0));
    InsightDelta {
        new: new.into_iter().map(|(_, i)| i.clone()).collect(),
        resolved: resolved.into_iter().map(|(_, i)| i.clone()).collect(),
    }
}

fn user_facing(index: &Index, i: usize) -> Option<String> {
    let n = &index.graph.nodes[i];
    if n.kind == NodeKind::Route {
        return Some("route".to_owned());
    }
    if index.is_test(i) {
        return None;
    }
    let kind = match n.entrypoint? {
        EntrypointKind::Main => "main",
        EntrypointKind::HttpHandler => "http_handler",
        EntrypointKind::UiHandler => "ui_handler",
        EntrypointKind::Cli => "cli",
        EntrypointKind::Job => "job",
        EntrypointKind::Test | EntrypointKind::Export => return None,
    };
    Some(kind.to_owned())
}

/// Breadth-first over incoming flow edges, so the first path found to each entrypoint is
/// the shortest; nearest entrypoints come first and the rest are counted.
fn impact_of(index: &Index, id: &str) -> ImpactSummary {
    let Some(target) = index.idx(id) else {
        return ImpactSummary::default();
    };
    let mut parent: HashMap<usize, usize> = HashMap::new();
    let mut seen = vec![false; index.graph.nodes.len()];
    seen[target] = true;
    let mut queue = VecDeque::from([target]);
    let mut hits: Vec<(usize, String)> = Vec::new();
    while let Some(i) = queue.pop_front() {
        for &ei in &index.incoming[i] {
            let edge = &index.graph.edges[ei];
            if !DEFAULT_FLOW_KINDS.contains(&edge.kind) {
                continue;
            }
            let Some(c) = index.idx(&edge.from) else {
                continue;
            };
            if seen[c] {
                continue;
            }
            seen[c] = true;
            parent.insert(c, i);
            queue.push_back(c);
            if let Some(kind) = user_facing(index, c) {
                hits.push((c, kind));
            }
        }
    }
    let omitted = hits.len().saturating_sub(IMPACT_CAP);
    hits.truncate(IMPACT_CAP);
    let entrypoints = hits
        .into_iter()
        .map(|(c, kind)| {
            let mut path = vec![index.graph.nodes[c].id.clone()];
            let mut cur = c;
            while let Some(&next) = parent.get(&cur) {
                path.push(index.graph.nodes[next].id.clone());
                cur = next;
            }
            ImpactEntry {
                node: index.graph.nodes[c].id.clone(),
                kind,
                path,
            }
        })
        .collect();
    ImpactSummary {
        entrypoints,
        omitted,
    }
}
