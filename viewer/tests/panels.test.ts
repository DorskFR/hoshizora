import { describe, expect, it } from "vitest";
import type { Backend } from "../src/api";
import { GraphIndex } from "../src/graph/query";
import { describe as describeInsight, groupInsights } from "../src/panels/insights-view";
import { InsightsModel, traceRow } from "../src/panels/lists.svelte";
import { NodeModel } from "../src/panels/node.svelte";
import { agentQuery, editorHref, listedEdges } from "../src/panels/node-view";
import { Store } from "../src/state";
import type {
  Edge,
  Graph,
  GraphNode,
  Insight,
  NodeDetail,
  NodeStats,
  TraceSummary,
} from "../src/types";

function node(id: string, extra: Partial<GraphNode> = {}): GraphNode {
  return {
    id,
    kind: "function",
    name: id,
    qualified_name: id,
    file: "src/a.ts",
    span: { start_line: 3, end_line: 9 },
    parent: null,
    effects: { direct: [], transitive: [] },
    entrypoint: null,
    ...extra,
  } as GraphNode;
}

function store(nodes: GraphNode[], backend: Partial<Backend>): Store {
  const s = new Store(backend as Backend);
  s.graph = { meta: { root: "/r/" }, nodes, edges: [] } as unknown as Graph;
  s.index = new GraphIndex(s.graph);
  return s;
}

const loop = (id: string): Insight =>
  ({ kind: "io_in_loop", node: id, effect: "db_read", line: 4 }) as Insight;

describe("node panel", () => {
  it("ignores a slow answer for a node that is no longer selected", async () => {
    const waiting = new Map<string, (d: NodeDetail) => void>();
    const s = store([node("a"), node("b")], {
      node: (id) => new Promise((resolve) => waiting.set(id, resolve)),
    });
    const model = new NodeModel(s);
    const detail = (id: string) =>
      ({ node: node(id), source: null, incoming: [], outgoing: [], stats: null }) as NodeDetail;
    s.select("a");
    s.select("b");
    waiting.get("b")?.(detail("b"));
    waiting.get("a")?.(detail("a"));
    await Promise.resolve();
    await Promise.resolve();
    expect(model.detail?.node.id).toBe("b");
    expect(model.loading).toBe(false);
    s.select(null);
    expect(model.empty).toBe(true);
  });

  const calls = (id: string, count: number) => ({ node: id, count }) as NodeStats;

  it("shows the figures just fetched, not those a heat metric left behind", async () => {
    let fresh: NodeStats | null = calls("a", 9);
    const s = store([node("a")], {
      node: async (id) =>
        ({ node: node(id), source: null, incoming: [], outgoing: [], stats: fresh }) as NodeDetail,
    });
    const model = new NodeModel(s);
    s.stats.set("a", calls("a", 1));
    s.select("a");
    await new Promise((r) => setTimeout(r));
    expect(model.stats?.count).toBe(9);
    expect(s.stats.get("a")?.count).toBe(9);
    s.stats.set("a", calls("a", 10));
    s.emit("stats", undefined);
    expect(model.stats?.count).toBe(10);
    fresh = null;
    s.select("a");
    await new Promise((r) => setTimeout(r));
    expect([model.stats, s.stats.has("a")]).toEqual([null, false]);
  });

  it("replaces all figures, so a function that went quiet does not keep its last ones", async () => {
    const answers = [[calls("a", 1), calls("b", 1)], [calls("b", 2)]];
    const s = store([node("a"), node("b")], {
      runtimeStats: async () => answers.shift() ?? [],
    });
    let told = 0;
    s.on("stats", () => told++);
    await s.loadStats();
    await s.loadStats();
    expect([...s.stats.values()]).toEqual([calls("b", 2)]);
    expect(told).toBe(2);
  });

  it("shows the error of a failed load", async () => {
    const s = store([node("a")], { node: () => Promise.reject(new Error("gone")) });
    const model = new NodeModel(s);
    s.select("a");
    await new Promise((r) => setTimeout(r));
    expect([model.error, model.loading, model.empty]).toEqual(["gone", false, false]);
  });

  it("quotes the agent query and links the editor", () => {
    expect(agentQuery("fn:a#it's", false)).toBe(`hoshizora query node 'fn:a#it'\\''s'`);
    expect(agentQuery("x", true)).toBe("hoshizora query impact --of 'x'");
    expect(editorHref(node("a"), "/r/")).toBe("vscode://file//r/src/a.ts:3");
    expect(editorHref(node("a", { file: null }), "/r")).toBeNull();
  });

  it("counts every edge but `contains` and lists the first 60", () => {
    const edges = Array.from({ length: 70 }, () => ({ kind: "calls" }) as Edge);
    const listed = listedEdges([{ kind: "contains" } as Edge, ...edges]);
    expect([listed.count, listed.shown.length]).toEqual([70, 60]);
  });
});

describe("insights and traces", () => {
  it("leaves findings in tests out until asked", async () => {
    const s = store([node("a"), node("t", { entrypoint: "test" } as Partial<GraphNode>)], {
      insights: () => Promise.resolve({ insights: [loop("a"), loop("t")] }),
    });
    const model = new InsightsModel(s);
    await model.toggle();
    expect([model.open, model.hidden, model.groups[0]?.items.length]).toEqual([true, 1, 1]);
    model.showTests = true;
    expect(model.groups[0]?.items.length).toBe(2);
  });

  it("keeps kinds and fields it does not know visible", () => {
    const odd = { kind: "brand_new", node: "a", depth: 2 } as unknown as Insight;
    expect(groupInsights([odd])[0]).toMatchObject({ label: "brand new", tone: "muted" });
    expect(describeInsight(odd)).toContain("depth: 2.00");
  });

  it("marks a trace with a failed span", () => {
    const span = { service: "api", start_unix_nanos: 0, end_unix_nanos: 5e6, error: true };
    const row = traceRow({
      trace_id: "t",
      root: "GET /",
      spans: [span],
    } as unknown as TraceSummary);
    expect(row.failed).toBe(true);
    expect(row.meta).toContain("5.0ms");
  });
});
