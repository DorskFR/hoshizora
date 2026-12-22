import { isTestNode } from "../graph/filters";
import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import type { EntrypointKind, GraphNode } from "../types";

export interface EntryGroup {
  key: string;
  title: () => string;
  hint: () => string;
  kinds: EntrypointKind[];
  optional?: "exports" | "tests";
}

const GROUPS: EntryGroup[] = [
  { key: "ui", title: m.entry_group_ui_title, hint: m.entry_group_ui_hint, kinds: ["ui_handler"] },
  {
    key: "http",
    title: m.entry_group_http_title,
    hint: m.entry_group_http_hint,
    kinds: ["http_handler"],
  },
  {
    key: "cli",
    title: m.entry_group_cli_title,
    hint: m.entry_group_cli_hint,
    kinds: ["main", "cli"],
  },
  {
    key: "job",
    title: m.entry_group_job_title,
    hint: m.entry_group_job_hint,
    kinds: ["job"],
  },
  {
    key: "export",
    title: m.entry_group_export_title,
    hint: m.entry_group_export_hint,
    kinds: ["export"],
    optional: "exports",
  },
  {
    key: "test",
    title: m.entry_group_test_title,
    hint: m.entry_group_test_hint,
    kinds: ["test"],
    optional: "tests",
  },
];

export interface EntryRow {
  node: GraphNode;
  title: string;
  where: string;
  search: string;
}

/** Entrypoints grouped for the picker; tests (by kind or by path) only when asked for. */
export function groupEntrypoints(
  index: GraphIndex,
  opts: { tests: boolean; exports: boolean },
): { group: EntryGroup; rows: EntryRow[] }[] {
  const byKind = new Map<EntrypointKind, GraphNode[]>();
  for (const n of index.graph.nodes) {
    if (!n.entrypoint) continue;
    if (!opts.tests && n.entrypoint !== "test" && isTestNode(n)) continue;
    const list = byKind.get(n.entrypoint);
    if (list) list.push(n);
    else byKind.set(n.entrypoint, [n]);
  }
  const out: { group: EntryGroup; rows: EntryRow[] }[] = [];
  for (const group of GROUPS) {
    if (group.optional === "tests" && !opts.tests) continue;
    if (group.optional === "exports" && !opts.exports) continue;
    const nodes = group.kinds.flatMap((k) => byKind.get(k) ?? []);
    if (!nodes.length) continue;
    const rows = nodes.map((n) => {
      const routes = (index.in.get(n.id) ?? [])
        .filter((e) => e.kind === "handles")
        .map((e) => index.node(e.from)?.name ?? "");
      const title = routes[0] ?? displayName(n);
      const where = routes.length
        ? `${displayName(n)} · ${shortPath(n.file)}`
        : shortPath(n.file) || n.qualified_name;
      return {
        node: n,
        title,
        where,
        search: `${title} ${where} ${n.qualified_name}`.toLowerCase(),
      };
    });
    rows.sort((a, b) =>
      group.key === "http"
        ? routePath(a.title).localeCompare(routePath(b.title)) || a.title.localeCompare(b.title)
        : (a.node.file ?? "").localeCompare(b.node.file ?? "") ||
          (a.node.span?.start_line ?? 0) - (b.node.span?.start_line ?? 0),
    );
    out.push({ group, rows });
  }
  return out;
}

function routePath(title: string): string {
  return title.replace(/^[A-Z]+\s+/, "");
}

function displayName(n: GraphNode): string {
  const id = n.id.slice(n.id.indexOf("#") + 1);
  return id.includes("::") || id.includes(".") ? id : n.name;
}

function shortPath(file: string | null): string {
  if (!file) return "";
  return file.replace(/^(crates\/|packages\/|apps\/)/, "").replace(/\/src\//, "/");
}

export function dirOf(file: string | null): string {
  if (!file) return "";
  const parts = shortPath(file).split("/");
  parts.pop();
  return parts.join("/");
}

export function baseOf(file: string | null): string {
  return file?.split("/").pop() ?? "";
}
