import { describe, expect, it, vi } from "vitest";
import type { Backend, ProjectsApi } from "../src/api";
import { groupAffected } from "../src/drawer/drawer.svelte";
import { PickerModel } from "../src/flows/picker.svelte";
import { GraphIndex } from "../src/graph/query";
import { ago, bytes } from "../src/home/format";
import { HomeModel } from "../src/home/home.svelte";
import { Store } from "../src/state";
import { SearchModel } from "../src/toolbar/search.svelte";
import type { Graph, GraphNode, Impact, Project, SearchHit } from "../src/types";

function graph(ids: Record<string, string | null>): GraphIndex {
  const nodes = Object.entries(ids).map(([id, entrypoint]) => ({
    id,
    kind: "function",
    name: id,
    qualified_name: id,
    file: `src/${id}.ts`,
    span: { start_line: 1, end_line: 2 },
    parent: null,
    effects: { direct: [], transitive: [] },
    entrypoint,
  })) as unknown as GraphNode[];
  return new GraphIndex({ meta: { root: "/" }, nodes, edges: [] } as unknown as Graph);
}

const project = (id: string, status: Project["status"]): Project =>
  ({ id, name: id, status, source: { kind: "path", path: "/x" } }) as unknown as Project;

describe("search", () => {
  const hits = ["a", "b", "t"].map((node) => ({ node, name: node, kind: "function" }));

  function model(search: Backend["search"]): SearchModel {
    const store = new Store({ search } as Backend);
    store.index = graph({ a: null, b: null, t: "test" });
    return new SearchModel(store);
  }

  it("leaves tests out until asked and wraps the active hit around", async () => {
    const m = model(() => Promise.resolve(hits as unknown as SearchHit[]));
    m.query = "x";
    await m.run();
    expect([m.open, m.hits.map((h) => h.id), m.hidden]).toEqual([true, ["a", "b"], 1]);
    expect(m.chosen()?.id).toBe("a");
    m.move(-1);
    expect(m.chosen()?.id).toBe("b");
    m.move(1);
    expect(m.chosen()?.id).toBe("a");
    m.showTests = true;
    expect(m.hits.length).toBe(3);
  });

  it("drops the answer to text that changed meanwhile", async () => {
    let answer: (h: SearchHit[]) => void = () => {};
    const m = model(
      () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    );
    m.query = "old";
    const run = m.run();
    m.query = "new";
    answer(hits as unknown as SearchHit[]);
    await run;
    expect([m.open, m.hits.length]).toEqual([false, 0]);
  });
});

describe("home", () => {
  it("opens the added project once it is ready", async () => {
    vi.useFakeTimers();
    const states = [project("p", "cloning"), project("p", "indexing"), project("p", "ready")];
    const open = vi.fn();
    const api = {
      add: () => Promise.resolve(states[0]),
      list: () => Promise.resolve([states.length > 1 ? states.shift() : states[0]]),
      storage: () => Promise.reject(new Error("old server")),
    } as unknown as ProjectsApi;
    const m = new HomeModel(api, open);
    m.url = " https://x/y ";
    await m.add();
    expect([m.url, m.openWhenReady, m.error]).toEqual(["", "p", null]);
    expect(open).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(3100);
    expect(open).toHaveBeenCalledExactlyOnceWith("p");
    vi.useRealTimers();
  });

  it("keeps the typed address when adding fails", async () => {
    const api = { add: () => Promise.reject(new Error("refused")) } as unknown as ProjectsApi;
    const m = new HomeModel(api, () => {});
    m.url = "https://x/y";
    await m.add();
    expect(m.url).toBe("https://x/y");
    expect(m.error).toContain("refused");
    expect(m.adding).toBe(false);
  });

  it("formats sizes and ages", () => {
    expect([bytes(900), bytes(2048), bytes(50 * 1024 ** 2)]).toEqual(["900 B", "2.0 KB", "50 MB"]);
    const now = Date.parse("2026-01-02T00:00:00Z");
    expect(ago("2026-01-01T22:00:00Z", now)).toContain("2");
    expect(ago("not a date", now)).toBe("not a date");
  });
});

it("the flow picker groups by directory and finds the first match", () => {
  const m = new PickerModel(graph({ alpha: "job", beta: "job", other: null }));
  expect(m.shown).toEqual([]);
  m.open = true;
  expect([m.total, m.shown[0]?.sections.length]).toEqual([2, 1]);
  m.query = "BETA";
  expect([m.total, m.first()]).toEqual([1, "beta"]);
  m.query = "nothing";
  expect(m.first()).toBeNull();
});

it("affected entrypoints are grouped by kind in order", () => {
  const entry = (node: string, kind: string) => ({ node, kind, path: [] });
  const groups = groupAffected([
    entry("a", "ui_handler"),
    entry("b", "job"),
    entry("c", "ui_handler"),
  ] as unknown as Impact["entrypoints"]);
  expect(groups.map((g) => [g.label, g.entries.length])).toEqual([
    ["ui handler", 2],
    ["job", 1],
  ]);
});
