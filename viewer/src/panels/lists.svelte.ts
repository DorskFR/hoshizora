import { isTestNode } from "../graph/filters";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import type { Insight, TraceSummary } from "../types";
import { fmtMs } from "../ui/dom";
import { groupInsights } from "./insights-view";

export class InsightsModel {
  open = $state(false);
  loading = $state(false);
  error = $state<string | null>(null);
  all = $state.raw<Insight[]>([]);
  showTests = $state(false);
  readonly outsideTests = $derived(this.all.filter((i) => !this.isTest(i)));
  readonly hidden = $derived(this.all.length - this.outsideTests.length);
  readonly groups = $derived(groupInsights(this.showTests ? this.all : this.outsideTests));

  constructor(private readonly store: Store) {}

  private isTest(i: Insight): boolean {
    const n = this.store.index.node(i.node);
    return n ? isTestNode(n) : false;
  }

  async toggle(show = !this.open): Promise<void> {
    this.open = show;
    if (!show) return;
    this.loading = true;
    this.error = null;
    try {
      this.all = (await this.store.backend.insights()).insights;
    } catch (err) {
      this.error = (err as Error).message;
    } finally {
      this.loading = false;
    }
  }
}

export interface TraceRow {
  trace: TraceSummary;
  failed: boolean;
  meta: string;
  when: string;
}

export function traceRow(trace: TraceSummary): TraceRow {
  const start = Math.min(...trace.spans.map((s) => s.start_unix_nanos));
  const end = Math.max(...trace.spans.map((s) => s.end_unix_nanos));
  const errors = trace.spans.filter((s) => s.error).length;
  const meta = {
    service: trace.spans[0]?.service ?? "",
    duration: fmtMs((end - start) / 1e6),
    count: trace.spans.length,
  };
  return {
    trace,
    failed: errors > 0,
    meta: errors ? m.lists_trace_meta_errors({ ...meta, errors }) : m.lists_trace_meta(meta),
    when: new Date(start / 1e6).toLocaleTimeString(),
  };
}

export class TracesModel {
  open = $state(false);
  loading = $state(false);
  error = $state<string | null>(null);
  traces = $state.raw<TraceSummary[]>([]);
  readonly rows = $derived(this.traces.map(traceRow));

  constructor(private readonly store: Store) {
    store.on("traces", (traces) => {
      this.traces = traces;
    });
  }

  async toggle(show = !this.open): Promise<void> {
    this.open = show;
    if (show) await this.refresh();
  }

  async refresh(): Promise<void> {
    this.loading = true;
    this.error = null;
    try {
      this.traces = await this.store.backend.traces(50);
      this.store.traces = this.traces;
    } catch (err) {
      this.error = (err as Error).message;
    } finally {
      this.loading = false;
    }
  }
}
