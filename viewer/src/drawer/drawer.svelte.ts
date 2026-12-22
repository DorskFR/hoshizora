import type { Impact, TraceSummary } from "../types";

type View = { kind: "impact"; impact: Impact } | { kind: "trace"; trace: TraceSummary };

/** The bottom drawer: what a change affects, or the spans of one trace. */
export class DrawerModel {
  view = $state.raw<View | null>(null);
  /** Replay speed of the shown trace. */
  speed = $state(1);

  showImpact(impact: Impact): void {
    this.view = { kind: "impact", impact };
  }

  showTrace(trace: TraceSummary): void {
    this.speed = 1;
    this.view = { kind: "trace", trace };
  }

  hide(): void {
    this.view = null;
  }
}

export interface EntrypointGroup {
  kind: string;
  label: string;
  entries: Impact["entrypoints"];
}

export function groupAffected(entrypoints: Impact["entrypoints"]): EntrypointGroup[] {
  const groups = new Map<string, Impact["entrypoints"]>();
  for (const e of entrypoints) {
    const list = groups.get(e.kind);
    if (list) list.push(e);
    else groups.set(e.kind, [e]);
  }
  return [...groups].map(([kind, entries]) => ({
    kind,
    label: kind.replace("_", " "),
    entries,
  }));
}
