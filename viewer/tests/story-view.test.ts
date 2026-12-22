import { describe, expect, it } from "vitest";
import { GraphIndex } from "../src/graph/query";
import { clampPanelWidth, NARROW, toggledWidth } from "../src/shell/width";
import { StoryModel } from "../src/story/story.svelte";
import { effectChips } from "../src/story/view";
import type { Effect, Graph, Story } from "../src/types";

const effect = (kind: string, target: string | null): Effect =>
  ({ kind, target, via: "x", line: 1, loop_depth: 0, awaited: true }) as unknown as Effect;

const story: Story = {
  root: "a",
  lanes: [{ id: "s", label: "server", kind: "service" }],
  steps: ["a", "b"].map((node, seq) => ({
    node,
    lane: "s",
    label: node,
    kind: "function",
    seq,
    effects: [],
    folded: seq ? [] : ["h1", "h2"],
  })),
  links: [],
  truncated: false,
} as unknown as Story;

function model(): StoryModel {
  const m = new StoryModel(new GraphIndex({ nodes: [], edges: [] } as unknown as Graph));
  m.width = 1000;
  m.height = 600;
  return m;
}

describe("story", () => {
  it("fits when shown and grows when helpers unfold", () => {
    const m = model();
    m.show(story, false);
    expect([m.title, m.note, m.open]).toEqual(["a", "", true]);
    const height = m.layout!.height;
    m.toggleHelpers("a");
    expect(m.layout!.height).toBeGreaterThan(height);
    m.toggleHelpers("a");
    expect(m.layout!.height).toBe(height);
  });

  it("keeps the point under the pointer still while zooming, within limits", () => {
    const m = model();
    m.show(story, false);
    const under = (at: number) => (at - m.x) / m.scale;
    const before = under(300);
    m.zoomBy(1.5, 300, 100);
    expect(under(300)).toBeCloseTo(before);
    m.zoomBy(1000);
    expect(m.scale).toBe(3);
    m.zoomBy(0.0001);
    expect(m.scale).toBe(0.15);
  });

  it("says when it is condensed in the browser, empty or failed", () => {
    const m = model();
    m.show(story, true);
    expect(m.note).not.toBe("");
    m.show({ ...story, steps: [] }, false);
    expect([m.layout, m.note === ""]).toEqual([null, false]);
    m.showError("a", "boom");
    expect([m.failed, m.note, m.story]).toEqual([true, "boom", null]);
  });

  it("shows distinct effects that fit and counts the rest", () => {
    const some = effectChips([effect("network", null), effect("network", null)], 206);
    expect([some.chips.length, some.more]).toEqual([1, null]);
    const many = effectChips(
      ["sessions", "accounts", "events", "users"].map((t) => effect("db_write", t)),
      206,
    );
    expect(many.chips.length + (many.more?.count ?? 0)).toBe(4);
    expect(many.more).not.toBeNull();
    const last = many.chips.at(-1)!;
    expect(last.x + last.width).toBeLessThanOrEqual(206);
  });
});

it("the panel width stays usable and toggles between narrow and wide", () => {
  expect([clampPanelWidth(10, 1000), clampPanelWidth(5000, 1000)]).toEqual([300, 800]);
  expect(toggledWidth(NARROW, 1000)).toBe(600);
  expect(toggledWidth(600, 1000)).toBe(NARROW);
});
