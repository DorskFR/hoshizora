import { EDGE_COLORS, EFFECT_COLORS, EFFECT_ICONS, SYNTHETIC_COLORS } from "../graph/colors";
import type { ColorBy } from "../graph/scene";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import type { EdgeKind, EffectKind, NodeKind } from "../types";
import { EFFECT_KINDS } from "../types";
import { h } from "./dom";

const EDGE_LEGEND: { kind: EdgeKind; note: (() => string) | null }[] = [
  { kind: "calls", note: m.legend_note_thin },
  { kind: "spawns", note: m.legend_note_dashed },
  { kind: "requests", note: m.legend_note_arc },
  { kind: "handles", note: m.legend_note_arrow },
  { kind: "reads", note: null },
  { kind: "writes", note: null },
];

const SHAPES: { kind: NodeKind; glyph: string }[] = [
  { kind: "route", glyph: "◆" },
  { kind: "table", glyph: "⬬" },
  { kind: "host", glyph: "■" },
  { kind: "topic", glyph: "◯" },
  { kind: "dependency", glyph: "▲" },
];

export class Legend {
  readonly el: HTMLElement;

  constructor(
    private readonly store: Store,
    onColorBy: (mode: ColorBy) => void,
  ) {
    const effects = h(
      "div",
      { class: "fx-toggles", role: "group", "aria-label": m.legend_effect_kinds() },
      ...EFFECT_KINDS.map((k) => this.effectToggle(k)),
    );
    const transitive = h("input", {
      type: "checkbox",
      id: "lg-transitive",
      onchange: () => this.setTransitive(transitive.checked),
    });
    const deps = h("input", {
      type: "checkbox",
      id: "lg-deps",
      onchange: () => {
        if (deps.checked) this.store.hideKinds.delete("dependency");
        else this.store.hideKinds.add("dependency");
        this.store.emit("view", undefined);
      },
    });
    const tests = h("input", {
      type: "checkbox",
      id: "lg-tests",
      onchange: () => {
        this.store.hideTests = !tests.checked;
        this.store.emit("view", undefined);
      },
    });
    const routes = h("input", {
      type: "checkbox",
      id: "lg-routes",
      onchange: () => {
        this.store.foldRoutes = !routes.checked;
        this.store.emit("view", undefined);
      },
    });
    const colorBy = h(
      "select",
      {
        "aria-label": m.legend_colour_label(),
        onchange: () => onColorBy(colorBy.value as ColorBy),
      },
      h("option", { value: "effect" }, m.legend_colour_effect()),
      h("option", { value: "package" }, m.legend_colour_package()),
    );
    const details = h(
      "details",
      { class: "legend-details" },
      h("summary", null, m.legend_summary()),
      h(
        "div",
        { class: "legend-row" },
        colorBy,
        h("label", { class: "check" }, tests, ` ${m.legend_tests()}`),
        h("label", { class: "check" }, routes, ` ${m.legend_routes_as_nodes()}`),
      ),
      h(
        "div",
        { class: "legend-row" },
        h("label", { class: "check" }, transitive, ` ${m.legend_transitive()}`),
        h("label", { class: "check" }, deps, ` ${m.legend_dependencies()}`),
      ),
      effects,
      h(
        "div",
        { class: "legend-edges" },
        ...EDGE_LEGEND.map((e) =>
          h(
            "span",
            { class: "legend-item" },
            h("i", {
              class: `edge-swatch edge-${e.kind}`,
              style: { background: EDGE_COLORS[e.kind] },
            }),
            e.note ? m.legend_edge_note({ kind: e.kind, note: e.note() }) : e.kind,
          ),
        ),
      ),
      h(
        "div",
        { class: "legend-shapes" },
        ...SHAPES.map((s) =>
          h(
            "span",
            { class: "legend-item" },
            h("i", { style: { color: SYNTHETIC_COLORS[s.kind] ?? "#fff" } }, s.glyph),
            s.kind,
          ),
        ),
        h("span", { class: "legend-item" }, h("i", { class: "halo" }), m.legend_entrypoint()),
        h("span", { class: "legend-item" }, h("i", { class: "dead-swatch" }), m.legend_dead()),
        h(
          "span",
          { class: "legend-item" },
          h("i", { class: "dim-swatch" }),
          m.legend_heuristic_edge(),
        ),
      ),
    );
    this.el = h("aside", { class: "legend", "aria-label": m.legend_label() }, details);
  }

  private effectToggle(kind: EffectKind): HTMLElement {
    const btn = h(
      "button",
      {
        class: "fx-toggle on",
        "aria-pressed": "true",
        style: { borderColor: EFFECT_COLORS[kind], color: EFFECT_COLORS[kind] },
        onclick: () => {
          const on = !this.store.effectFilter.has(kind);
          if (on) this.store.effectFilter.add(kind);
          else this.store.effectFilter.delete(kind);
          btn.classList.toggle("on", on);
          btn.setAttribute("aria-pressed", String(on));
          this.store.emit("view", undefined);
        },
      },
      `${EFFECT_ICONS[kind]} ${kind}`,
    );
    return btn;
  }

  private setTransitive(on: boolean): void {
    this.store.transitive = on;
    this.store.emit("view", undefined);
  }
}
