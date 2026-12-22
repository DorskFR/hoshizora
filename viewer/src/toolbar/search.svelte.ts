import { isTestNode } from "../graph/filters";
import type { Store } from "../state";
import type { SearchHit } from "../types";

const DEBOUNCE_MS = 120;
const ASKED = 80;
const SHOWN = 14;
const STORY_KINDS = new Set(["function", "route", "type"]);

export interface Hit {
  id: string;
  name: string;
  kind: string;
  entrypoint: string | null;
  where: string;
  hasStory: boolean;
}

/** The toolbar's symbol search: hits of the typed text, tests left out until asked for. */
export class SearchModel {
  query = $state("");
  open = $state(false);
  active = $state(-1);
  showTests = $state(false);
  private all = $state.raw<SearchHit[]>([]);
  private readonly outsideTests = $derived(this.all.filter((h) => !this.isTest(h)));
  readonly hidden = $derived(this.all.length - this.outsideTests.length);
  readonly hits = $derived(
    (this.showTests ? this.all : this.outsideTests).slice(0, SHOWN).map((h) => this.hit(h)),
  );
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly store: Store) {}

  private isTest(h: SearchHit): boolean {
    const n = this.store.index.node(h.node);
    return n ? isTestNode(n) : false;
  }

  private hit(h: SearchHit): Hit {
    const n = this.store.index.node(h.node);
    const line = n?.span ? `:${n.span.start_line}` : "";
    return {
      id: h.node,
      name: h.name,
      kind: n?.entrypoint === "test" ? "test" : h.kind,
      entrypoint: n?.entrypoint && n.entrypoint !== "test" ? n.entrypoint.replace("_", " ") : null,
      where: n?.file ? `${n.file}${line}` : h.qualified_name,
      hasStory: STORY_KINDS.has(h.kind),
    };
  }

  typed(): void {
    clearTimeout(this.timer);
    if (!this.query.trim()) {
      this.open = false;
      return;
    }
    this.timer = setTimeout(() => void this.run(), DEBOUNCE_MS);
  }

  async run(): Promise<void> {
    const q = this.query.trim();
    let all: SearchHit[] = [];
    try {
      all = await this.store.backend.search(q, ASKED);
    } catch {
      /* shown as no matches */
    }
    if (this.query.trim() !== q) return;
    this.all = all;
    this.active = -1;
    this.open = true;
  }

  move(by: 1 | -1): void {
    const n = this.hits.length;
    const from = this.active < 0 && by < 0 ? 0 : this.active;
    if (n) this.active = (from + by + n) % n;
  }

  /** The hit Enter picks: the active one, else the first. */
  chosen(): Hit | null {
    return this.hits[this.active] ?? this.hits[0] ?? null;
  }

  clear(): void {
    clearTimeout(this.timer);
    this.query = "";
    this.open = false;
  }
}
