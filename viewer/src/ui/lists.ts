import { isTestNode } from "../graph/filters";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import type { Insight, TraceSummary } from "../types";
import { clear, fmtMs, fmtNanos, fmtRate, h, shortId } from "./dom";

const INSIGHT_LABELS: Partial<Record<string, () => string>> = {
  inefficient: m.lists_kind_inefficient,
  hot_path: m.lists_kind_hot_path,
  waiting: m.lists_kind_waiting,
  parallelisable: m.lists_kind_parallelisable,
  io_in_loop: m.lists_kind_io_in_loop,
  never_observed: m.lists_kind_never_observed,
  unhandled_values: m.lists_kind_unhandled_values,
  read_then_write: m.lists_kind_read_then_write,
};

const INSIGHTS_PER_GROUP = 40;

export class InsightsPanel {
  readonly el: HTMLElement;
  private readonly body: HTMLElement;
  private all: Insight[] = [];
  private showTests = false;

  constructor(
    private readonly store: Store,
    private readonly onPick: (insight: Insight) => void,
  ) {
    this.body = h("div", { class: "panel-body" });
    this.el = h(
      "section",
      { class: "side-list", hidden: true, "aria-label": m.lists_insights_title() },
      h(
        "div",
        { class: "drawer-head" },
        h("span", { class: "drawer-title" }, m.lists_insights_title()),
        h("span", { class: "spacer" }),
        h(
          "button",
          {
            class: "ghost small",
            "aria-label": m.lists_close_insights(),
            onclick: () => this.toggle(false),
          },
          "✕",
        ),
      ),
      this.body,
    );
  }

  async toggle(show = this.el.hidden): Promise<void> {
    this.el.hidden = !show;
    if (!show) return;
    clear(this.body);
    this.body.append(h("div", { class: "muted pad" }, m.lists_loading()));
    try {
      const { insights } = await this.store.backend.insights();
      this.all = insights;
      this.render();
    } catch (err) {
      clear(this.body);
      this.body.append(h("div", { class: "error pad" }, (err as Error).message));
    }
  }

  private render(): void {
    clear(this.body);
    const isTest = (i: Insight) => {
      const n = this.store.index.node(i.node);
      return n ? isTestNode(n) : false;
    };
    const insights = this.showTests ? this.all : this.all.filter((i) => !isTest(i));
    const hidden = this.all.length - insights.length;
    if (hidden || this.showTests) {
      const box = h("input", {
        type: "checkbox",
        checked: this.showTests,
        onchange: () => {
          this.showTests = box.checked;
          this.render();
        },
      });
      this.body.append(
        h(
          "label",
          { class: "check small muted" },
          box,
          this.showTests
            ? ` ${m.lists_include_tests()}`
            : ` ${m.lists_include_tests_hidden({ count: hidden })}`,
        ),
      );
    }
    if (!insights.length) {
      this.body.append(
        h(
          "p",
          { class: "muted pad" },
          this.all.length ? m.lists_all_in_tests() : m.lists_no_findings(),
        ),
      );
      return;
    }
    const groups = new Map<Insight["kind"], Insight[]>();
    for (const i of insights) {
      const list = groups.get(i.kind);
      if (list) list.push(i);
      else groups.set(i.kind, [i]);
    }
    for (const [kind, items] of groups) {
      const group = h(
        "details",
        { class: "insight-group" },
        h(
          "summary",
          null,
          `${INSIGHT_LABELS[kind]?.() ?? kind.replace(/_/g, " ")} `,
          h("span", { class: "count" }, String(items.length)),
        ),
      );
      group.open = this.body.querySelector("details") === null || items.length <= 8;
      for (const i of items.slice(0, INSIGHTS_PER_GROUP)) {
        const n = this.store.index.node(i.node);
        group.append(
          h(
            "button",
            { class: `insight insight-${i.kind}`, onclick: () => this.onPick(i) },
            h("b", null, n?.name ?? shortId(i.node)),
            n?.file && h("span", { class: "muted small mono" }, n.file),
            h("span", { class: "muted small" }, describe(i)),
          ),
        );
      }
      if (items.length > INSIGHTS_PER_GROUP)
        group.append(
          h(
            "p",
            { class: "muted small pad" },
            m.lists_more({ count: items.length - INSIGHTS_PER_GROUP }),
          ),
        );
      this.body.append(group);
    }
  }
}

function describe(i: Insight): string {
  const known = describeKnown(i);
  const extra = extraFields(
    Object.fromEntries(Object.entries(i).filter(([k]) => !KNOWN_FIELDS.has(k))),
  );
  return extra ? `${known} · ${extra}` : known;
}

const KNOWN_FIELDS = new Set([
  "kind",
  "node",
  "self_p95_nanos",
  "complexity",
  "reasons",
  "rate_per_sec",
  "p95_nanos",
  "wait_ratio",
  "on",
  "children",
  "saved_nanos",
  "effect",
  "line",
  "observed_calls_per_parent",
]);

function describeKnown(i: Insight): string {
  switch (i.kind) {
    case "inefficient":
      return m.lists_inefficient({
        self:
          i.self_p95_nanos == null
            ? m.lists_no_runtime_data()
            : m.lists_self_p95({ time: fmtNanos(i.self_p95_nanos) }),
        complexity: i.complexity,
        reasons: i.reasons.join(", "),
      });
    case "hot_path":
      return m.lists_hot_path({ rate: fmtRate(i.rate_per_sec), p95: fmtNanos(i.p95_nanos) });
    case "waiting":
      return m.lists_waiting({
        percent: Math.round(i.wait_ratio * 100),
        on: i.on.map(shortId).join(", "),
      });
    case "parallelisable":
      return m.lists_parallelisable({
        count: i.children.length,
        saved: fmtNanos(i.saved_nanos),
      });
    case "io_in_loop":
      return i.observed_calls_per_parent
        ? m.lists_io_in_loop_calls({
            effect: i.effect,
            line: i.line,
            calls: i.observed_calls_per_parent.toFixed(1),
          })
        : m.lists_io_in_loop({ effect: i.effect, line: i.line });
    case "never_observed":
      return m.lists_never_observed();
    case "unhandled_values":
      return m.lists_unhandled_values({
        domain: i.domain,
        missing: i.missing.join(", "),
        fallback: i.default,
        line: i.line,
      });
    case "read_then_write":
      return m.lists_read_then_write({
        table: i.table,
        readLine: i.read_line,
        write: i.write,
        writeLine: i.write_line,
      });
    default:
      return extraFields(i);
  }
}

/** Unknown insight kinds and fields are shown as `key: value` so new backend findings stay visible. */
function extraFields(i: object): string {
  return Object.entries(i)
    .filter(([k]) => k !== "kind" && k !== "node")
    .map(
      ([k, v]) =>
        `${k}: ${typeof v === "number" ? (k.endsWith("_nanos") ? fmtNanos(v) : v.toFixed(2)) : Array.isArray(v) ? v.map((x) => (typeof x === "string" ? shortId(x) : String(x))).join(", ") : String(v)}`,
    )
    .join(" · ");
}

export class TracesPanel {
  readonly el: HTMLElement;
  private readonly body: HTMLElement;

  constructor(
    private readonly store: Store,
    private readonly onPick: (trace: TraceSummary) => void,
  ) {
    this.body = h("div", { class: "panel-body" });
    this.el = h(
      "section",
      { class: "side-list", hidden: true, "aria-label": m.lists_traces_title() },
      h(
        "div",
        { class: "drawer-head" },
        h("span", { class: "drawer-title" }, m.lists_traces_title()),
        h("span", { class: "spacer" }),
        h("button", { class: "ghost small", onclick: () => this.refresh() }, "↻"),
        h(
          "button",
          {
            class: "ghost small",
            "aria-label": m.lists_close_traces(),
            onclick: () => this.toggle(false),
          },
          "✕",
        ),
      ),
      this.body,
    );
    store.on("traces", (traces) => this.render(traces));
  }

  async toggle(show = this.el.hidden): Promise<void> {
    this.el.hidden = !show;
    if (show) await this.refresh();
  }

  async refresh(): Promise<void> {
    try {
      this.store.traces = await this.store.backend.traces(50);
      this.render(this.store.traces);
    } catch (err) {
      clear(this.body);
      this.body.append(h("div", { class: "error pad" }, (err as Error).message));
    }
  }

  private render(traces: TraceSummary[]): void {
    if (this.el.hidden) return;
    clear(this.body);
    if (!traces.length) {
      this.body.append(h("p", { class: "muted pad" }, m.lists_no_traces()));
      return;
    }
    for (const t of traces) {
      const t0 = Math.min(...t.spans.map((s) => s.start_unix_nanos));
      const t1 = Math.max(...t.spans.map((s) => s.end_unix_nanos));
      const errors = t.spans.filter((s) => s.error).length;
      this.body.append(
        h(
          "button",
          { class: `trace${errors ? " err" : ""}`, onclick: () => this.onPick(t) },
          h("b", null, t.root),
          h(
            "span",
            { class: "muted small" },
            errors
              ? m.lists_trace_meta_errors({
                  service: t.spans[0]?.service ?? "",
                  duration: fmtMs((t1 - t0) / 1e6),
                  count: t.spans.length,
                  errors,
                })
              : m.lists_trace_meta({
                  service: t.spans[0]?.service ?? "",
                  duration: fmtMs((t1 - t0) / 1e6),
                  count: t.spans.length,
                }),
          ),
          h(
            "span",
            { class: "muted small mono" },
            `${t.trace_id} · ${new Date(t0 / 1e6).toLocaleTimeString()}`,
          ),
        ),
      );
    }
  }
}
