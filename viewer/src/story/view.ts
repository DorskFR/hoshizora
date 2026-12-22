import { shortId } from "../format";
import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import type { Effect, EffectKind, LaneKind, Story, StoryLink } from "../types";
import { fitText, type StepBox, textWidth } from "./layout";

export const LANE_COLORS: Record<LaneKind, string> = {
  ui: "var(--c-blue)",
  service: "var(--c-teal)",
  worker: "var(--c-violet)",
  queue: "var(--c-amber)",
  database: "var(--c-gold)",
  external: "var(--c-text-muted)",
};

export const LANE_HINT: Record<LaneKind, () => string> = {
  ui: m.story_lane_hint_ui,
  service: m.story_lane_hint_service,
  worker: m.story_lane_hint_worker,
  queue: m.story_lane_hint_queue,
  database: m.story_lane_hint_database,
  external: m.story_lane_hint_external,
};

const EFFECT_WORDS: Record<EffectKind, () => string> = {
  network: m.story_effect_network,
  db_read: m.story_effect_db_read,
  db_write: m.story_effect_db_write,
  db_delete: m.story_effect_db_delete,
  fs_read: m.story_effect_fs_read,
  fs_write: m.story_effect_fs_write,
  process: m.story_effect_process,
  spawn: m.story_effect_spawn,
  join: m.story_effect_join,
  lock: m.story_effect_lock,
  publish: m.story_effect_publish,
  subscribe: m.story_effect_subscribe,
  sleep: m.story_effect_sleep,
  blocking: m.story_effect_blocking,
};

const CHIP_FONT = 10.5;
const CHIP_PAD = 12;
const CHIP_GAP = 4;
const EDGE = 8;
const MORE_W = 34;
const MIN_CHIP_ROOM = 40;

export function storyTitle(story: Story, index: GraphIndex): string {
  const root = story.steps.find((s) => s.node === story.root);
  return root?.label ?? index.node(story.root)?.name ?? shortId(story.root);
}

export function storySummary(story: Story): string {
  const helpers = story.steps.reduce((n, s) => n + s.folded.length, 0);
  return [
    m.story_sub_steps({ steps: story.steps.length, lanes: story.lanes.length }),
    helpers > 0 && m.story_sub_helpers({ count: helpers }),
    story.truncated && m.story_sub_truncated(),
    m.story_sub_click(),
  ]
    .filter(Boolean)
    .join(" · ");
}

/** `approximate`: condensed in the browser because the server has no `/api/story`. */
export function storyNote(story: Story, approximate: boolean): string {
  if (!story.steps.length) return m.story_note_empty();
  return [
    approximate && m.story_note_approximate(),
    story.truncated && m.story_note_truncated(),
    story.steps.length === 1 && m.story_note_unresolved(),
  ]
    .filter(Boolean)
    .join(" ");
}

export function linkTitle(link: StoryLink): string {
  return [link.kind, link.label, link.detached && m.story_not_awaited(), link.confidence]
    .filter(Boolean)
    .join(" · ");
}

/** File and line under the label of a step, or its kind. */
export function stepPlace(box: StepBox, index: GraphIndex): string {
  const node = index.node(box.step.node);
  if (!node?.file) return box.step.kind;
  const line = node.span ? `:${node.span.start_line}` : "";
  return `${node.file.split("/").pop()}${line}`;
}

export interface EffectChip {
  x: number;
  width: number;
  text: string;
  title: string;
  kind: EffectKind;
}

/** The effects of a step as chips that fit a box `width` wide, and how many did not. */
export function effectChips(
  effects: Effect[],
  width: number,
): { chips: EffectChip[]; more: { x: number; count: number } | null } {
  const distinct = [...new Map(effects.map((e) => [`${e.kind}|${e.target ?? ""}`, e])).values()];
  const chips: EffectChip[] = [];
  let x = EDGE;
  for (const [i, e] of distinct.entries()) {
    const isLast = i === distinct.length - 1;
    const room = width - x - EDGE - (isLast ? 0 : MORE_W);
    if (room < MIN_CHIP_ROOM) return { chips, more: { x, count: distinct.length - i } };
    const full = e.target ? `${EFFECT_WORDS[e.kind]()} ${e.target}` : EFFECT_WORDS[e.kind]();
    const text = fitText(full, room - CHIP_PAD, CHIP_FONT);
    const chip = textWidth(text, CHIP_FONT) + CHIP_PAD;
    chips.push({
      x,
      width: chip,
      text,
      title: [e.kind, e.target, e.via && m.story_chip_via({ via: e.via })]
        .filter(Boolean)
        .join(" "),
      kind: e.kind,
    });
    x += chip + CHIP_GAP;
  }
  return { chips, more: null };
}

/** Shortens an SVG text to `max` measured pixels; the whole text becomes its tooltip. */
export function clamp(full: string, max: number): (el: SVGTextElement) => void {
  return (el) => {
    el.textContent = full;
    if (el.getComputedTextLength() <= max) return;
    let low = 1;
    let high = full.length;
    while (low < high) {
      const middle = (low + high + 1) >> 1;
      el.textContent = `${full.slice(0, middle)}…`;
      if (el.getComputedTextLength() <= max) low = middle;
      else high = middle - 1;
    }
    el.textContent = `${full.slice(0, low)}…`;
    const title = document.createElementNS("http://www.w3.org/2000/svg", "title");
    title.textContent = full;
    el.append(title);
  };
}
