import type { GraphIndex } from "../graph/query";
import { dirOf, type EntryGroup, type EntryRow, groupEntrypoints } from "./entrypoints";

const PAGE = 300;

export interface ShownGroup {
  group: EntryGroup;
  count: number;
  /** Rows under the directory they are in; routes have no directory. */
  sections: { dir: string; rows: EntryRow[] }[];
  /** The first page is shown and there is more. */
  cut: boolean;
}

function byDirectory(group: EntryGroup, rows: EntryRow[]): ShownGroup["sections"] {
  const sections: ShownGroup["sections"] = [];
  for (const row of rows) {
    const dir = group.key === "http" ? "" : dirOf(row.node.file);
    const last = sections.at(-1);
    if (last?.dir === dir) last.rows.push(row);
    else sections.push({ dir, rows: [row] });
  }
  return sections;
}

/** State of the dialog that lists the entrypoints flows start from. */
export class PickerModel {
  open = $state(false);
  query = $state("");
  tests = $state(false);
  exports = $state(false);
  private whole = $state<string[]>([]);
  private readonly groups = $derived(this.grouped());
  readonly shown = $derived(this.filter());
  readonly total = $derived(this.shown.reduce((n, g) => n + g.count, 0));

  constructor(private readonly index: GraphIndex) {}

  private grouped(): ReturnType<typeof groupEntrypoints> {
    if (!this.open) return [];
    return groupEntrypoints(this.index, { tests: this.tests, exports: this.exports });
  }

  private filter(): ShownGroup[] {
    const terms = this.query.toLowerCase().split(/\s+/).filter(Boolean);
    return this.groups.map(({ group, rows }) => {
      const matches = rows.filter((r) => terms.every((t) => r.search.includes(t)));
      const cut = matches.length > PAGE && !this.whole.includes(group.key);
      return {
        group,
        count: matches.length,
        sections: byDirectory(group, cut ? matches.slice(0, PAGE) : matches),
        cut,
      };
    });
  }

  first(): string | null {
    return this.shown.find((g) => g.count)?.sections[0]?.rows[0]?.node.id ?? null;
  }

  showWhole(key: string): void {
    this.whole = [...this.whole, key];
  }
}
