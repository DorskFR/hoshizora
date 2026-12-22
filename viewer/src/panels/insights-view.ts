import { m } from "../paraglide/messages.js";
import type { Insight } from "../types";
import { fmtNanos, fmtRate, shortId } from "../ui/dom";

const LABELS: Partial<Record<string, () => string>> = {
  inefficient: m.lists_kind_inefficient,
  hot_path: m.lists_kind_hot_path,
  waiting: m.lists_kind_waiting,
  parallelisable: m.lists_kind_parallelisable,
  io_in_loop: m.lists_kind_io_in_loop,
  never_observed: m.lists_kind_never_observed,
  unhandled_values: m.lists_kind_unhandled_values,
  read_then_write: m.lists_kind_read_then_write,
};

type Tone = "danger" | "warn" | "info" | "violet" | "muted";

const TONES: Partial<Record<string, Tone>> = {
  inefficient: "danger",
  read_then_write: "danger",
  hot_path: "warn",
  io_in_loop: "warn",
  waiting: "info",
  parallelisable: "violet",
};

export interface InsightGroup {
  kind: Insight["kind"];
  label: string;
  tone: Tone;
  items: Insight[];
}

export function groupInsights(insights: Insight[]): InsightGroup[] {
  const groups = new Map<Insight["kind"], Insight[]>();
  for (const i of insights) {
    const list = groups.get(i.kind);
    if (list) list.push(i);
    else groups.set(i.kind, [i]);
  }
  return [...groups].map(([kind, items]) => ({
    kind,
    label: LABELS[kind]?.() ?? kind.replace(/_/g, " "),
    tone: TONES[kind] ?? "muted",
    items,
  }));
}

export function describe(i: Insight): string {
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
