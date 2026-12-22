import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import type { Story } from "../types";
import { layoutStory } from "./layout";
import { storyNote, storySummary, storyTitle } from "./view";

/** Height the lane headers take at the top of the stage. */
export const HEADER_H = 48;
const MARGIN = 12;
const ZOOM = { min: 0.15, max: 3, readable: 0.8, fitted: 1.15 };

/** The open story and how its diagram is panned and zoomed. */
export class StoryModel {
  open = $state(false);
  title = $state("");
  summary = $state("");
  note = $state("");
  failed = $state(false);
  story = $state.raw<Story | null>(null);
  selected = $state<string | null>(null);
  /** Steps showing the helpers folded into them. */
  expanded = $state.raw<ReadonlySet<string>>(new Set());
  scale = $state(1);
  x = $state(0);
  y = $state(HEADER_H);
  /** Size of the stage, kept by the view. */
  width = $state(0);
  height = $state(0);
  readonly layout = $derived(
    this.story?.steps.length ? layoutStory(this.story, this.expanded) : null,
  );

  constructor(readonly index: GraphIndex) {}

  get root(): string | null {
    return this.story?.root ?? null;
  }

  showLoading(name: string): void {
    this.open = true;
    this.story = null;
    this.title = name;
    this.summary = m.story_loading();
    this.note = "";
    this.failed = false;
  }

  showError(name: string, message: string): void {
    this.showLoading(name);
    this.summary = "";
    this.note = message;
    this.failed = true;
  }

  show(story: Story, approximate: boolean): void {
    this.open = true;
    this.failed = false;
    this.expanded = new Set();
    this.story = story;
    this.title = storyTitle(story, this.index);
    this.summary = storySummary(story);
    this.note = storyNote(story, approximate);
    this.fit("width");
  }

  hide(): void {
    this.open = false;
    this.story = null;
  }

  toggleHelpers(id: string): void {
    const next = new Set(this.expanded);
    if (!next.delete(id)) next.add(id);
    this.expanded = next;
  }

  pan(dx: number, dy: number): void {
    this.x += dx;
    this.y += dy;
  }

  /** Zooms around a point of the stage, its centre by default. */
  zoomBy(factor: number, atX = this.width / 2, atY = this.height / 2): void {
    const scale = Math.min(ZOOM.max, Math.max(ZOOM.min, this.scale * factor));
    this.x = atX - ((atX - this.x) * scale) / this.scale;
    this.y = atY - ((atY - this.y) * scale) / this.scale;
    this.scale = scale;
  }

  /** `width` fits the lanes across and starts at the top; `all` fits the whole diagram. */
  fit(mode: "width" | "all"): void {
    const layout = this.layout;
    if (!layout) return;
    const across = Math.max(200, this.width - 2 * MARGIN) / layout.width;
    const down = Math.max(200, this.height - HEADER_H - 16) / layout.height;
    const wanted =
      mode === "width"
        ? Math.max(Math.min(ZOOM.fitted, across), ZOOM.readable)
        : Math.min(ZOOM.fitted, across, down);
    this.scale = Math.max(ZOOM.min, wanted);
    this.x = Math.max(MARGIN, (this.width - layout.width * this.scale) / 2);
    this.y = HEADER_H + 4;
  }
}
