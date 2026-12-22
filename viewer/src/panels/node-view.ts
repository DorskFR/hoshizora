import { fmtNanos, fmtRate } from "../format";
import { m } from "../paraglide/messages.js";
import type { Edge, Effect, GraphNode, NodeStats } from "../types";

export interface Row {
  label: string;
  value: string;
  mono?: boolean;
  hint?: string;
}

const STORY_KINDS = new Set(["function", "route", "type"]);
const EDGES_SHOWN = 60;

export function hasStory(n: GraphNode): boolean {
  return STORY_KINDS.has(n.kind);
}

export function location(n: GraphNode): string {
  if (!n.file) return "";
  return n.span ? `${n.file}:${n.span.start_line}–${n.span.end_line}` : n.file;
}

export function editorHref(n: GraphNode, root: string): string | null {
  return n.file
    ? `vscode://file/${root.replace(/\/$/, "")}/${n.file}:${n.span?.start_line ?? 1}`
    : null;
}

export function effectDetail(e: Effect): string {
  return [
    m.panel_effect_via({ via: e.via, line: e.line }),
    e.loop_depth > 0 && m.panel_effect_in_loop({ depth: e.loop_depth }),
    e.awaited && m.panel_effect_awaited(),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Effects a node only reaches through what it calls. */
export function transitiveOnly(n: GraphNode): Effect["kind"][] {
  return n.effects.transitive.filter((k) => !n.effects.direct.some((e) => e.kind === k));
}

export function facts(f: NonNullable<GraphNode["function"]>): Row[] {
  const flags = [
    f.is_async && m.panel_flag_async(),
    f.is_method && m.panel_flag_method(),
    f.recursive && m.panel_flag_recursive(),
    f.visibility,
  ];
  const rows: Row[] = [
    { label: m.panel_returns(), value: f.returns ?? "—", mono: true },
    { label: m.panel_flags(), value: flags.filter(Boolean).join(" · ") },
  ];
  if (f.attributes.length)
    rows.push({
      label: m.panel_attributes(),
      value: f.attributes.map((a) => `@${a}`).join(" "),
      mono: true,
    });
  rows.push(
    {
      label: m.panel_complexity(),
      value: m.panel_complexity_value({ time: f.complexity.time, space: f.complexity.space }),
      mono: true,
      hint: f.complexity.basis.join("; ") || undefined,
    },
    {
      label: m.panel_cyclomatic(),
      value: m.panel_cyclomatic_value({
        cyclomatic: f.cyclomatic,
        branches: f.branches,
        loops: f.loops,
        depth: f.max_loop_depth,
      }),
    },
    { label: m.panel_fan(), value: m.panel_fan_value({ fanIn: f.fan_in, fanOut: f.fan_out }) },
  );
  return rows;
}

export function statTiles(s: NodeStats): Row[] {
  const waiting = s.total_nanos ? Math.round((s.wait_nanos / s.total_nanos) * 100) : 0;
  return [
    { label: m.panel_stat_rate(), value: fmtRate(s.rate_per_sec) },
    { label: m.panel_stat_count(), value: String(s.count) },
    { label: m.panel_stat_errors(), value: String(s.errors) },
    { label: "p50", value: fmtNanos(s.p50_nanos) },
    { label: "p95", value: fmtNanos(s.p95_nanos) },
    { label: "p99", value: fmtNanos(s.p99_nanos) },
    { label: m.panel_stat_self(), value: fmtNanos(s.count ? s.self_nanos / s.count : 0) },
    { label: m.panel_stat_waiting(), value: `${waiting}%` },
    { label: m.panel_stat_max(), value: fmtNanos(s.max_nanos) },
  ];
}

/** The edges listed in the panel and how many there are, `contains` left out. */
export function listedEdges(edges: Edge[]): { count: number; shown: Edge[] } {
  const all = edges.filter((e) => e.kind !== "contains");
  return { count: all.length, shown: all.slice(0, EDGES_SHOWN) };
}

export function edgeDetail(e: Edge): string {
  return [
    e.confidence,
    e.line && m.panel_edge_line({ line: e.line }),
    e.loop_depth && m.panel_edge_loop(),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** Strips the indentation shared by every non-blank line, so nested code starts at column 0. */
export function dedent(text: string): string {
  const lines = text.split("\n");
  let min = Number.POSITIVE_INFINITY;
  for (const l of lines) {
    if (!l.trim()) continue;
    min = Math.min(min, l.length - l.trimStart().length);
  }
  if (!Number.isFinite(min) || min === 0) return text;
  return lines.map((l) => l.slice(Math.min(min, l.length - l.trimStart().length))).join("\n");
}

/** The CLI query that prints what the panel shows, for an agent to run. */
export function agentQuery(id: string, impact: boolean): string {
  const quoted = `'${id.replace(/'/g, `'\\''`)}'`;
  return impact ? `hoshizora query impact --of ${quoted}` : `hoshizora query node ${quoted}`;
}
