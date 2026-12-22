<script lang="ts">
import { Checkbox, Cluster, Disclosure, Select, Stack, Text, Toggle } from "@dorsk/tsumikit";
import { EDGE_COLORS, EFFECT_COLORS, EFFECT_ICONS, SYNTHETIC_COLORS } from "../graph/colors";
import type { ColorBy } from "../graph/scene";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import { type EdgeKind, EFFECT_KINDS, type EffectKind, type NodeKind } from "../types";

let { store, oncolor }: { store: Store; oncolor: (mode: ColorBy) => void } = $props();

const EDGES: { kind: EdgeKind; note?: () => string }[] = [
  { kind: "calls", note: m.legend_note_thin },
  { kind: "spawns", note: m.legend_note_dashed },
  { kind: "requests", note: m.legend_note_arc },
  { kind: "handles", note: m.legend_note_arrow },
  { kind: "reads" },
  { kind: "writes" },
];
const SHAPES: { kind: NodeKind; glyph: string }[] = [
  { kind: "route", glyph: "◆" },
  { kind: "table", glyph: "⬬" },
  { kind: "host", glyph: "■" },
  { kind: "topic", glyph: "◯" },
  { kind: "dependency", glyph: "▲" },
];

// The map reads these from the store, whose fields are not reactive.
let effects = $state([...store.effectFilter]);
let tests = $state(!store.hideTests);
let routes = $state(!store.foldRoutes);
let transitive = $state(store.transitive);
let dependencies = $state(!store.hideKinds.has("dependency"));

function apply() {
  store.hideTests = !tests;
  store.foldRoutes = !routes;
  store.transitive = transitive;
  if (dependencies) store.hideKinds.delete("dependency");
  else store.hideKinds.add("dependency");
  store.effectFilter = new Set(effects);
  store.emit("view", undefined);
}

function toggleEffect(kind: EffectKind) {
  effects = effects.includes(kind) ? effects.filter((k) => k !== kind) : [...effects, kind];
  apply();
}
</script>

<aside class="legend" aria-label={m.legend_label()}>
  <Disclosure chevron="start" size="compact">
    {#snippet header()}{m.legend_summary()}{/snippet}
    <Stack gap="var(--sp-3)">
      <Select
        size="sm"
        aria-label={m.legend_colour_label()}
        options={[
          { value: "effect", label: m.legend_colour_effect() },
          { value: "package", label: m.legend_colour_package() },
        ]}
        value="effect"
        onchange={(ev: Event & { currentTarget: HTMLSelectElement }) =>
          oncolor(ev.currentTarget.value as ColorBy)}
      />
      <div class="checks">
        <Checkbox size="sm" bind:checked={tests} onchange={apply} label={m.legend_tests()} />
        <Checkbox size="sm" bind:checked={routes} onchange={apply} label={m.legend_routes_as_nodes()} />
        <Checkbox size="sm" bind:checked={transitive} onchange={apply} label={m.legend_transitive()} />
        <Checkbox size="sm" bind:checked={dependencies} onchange={apply} label={m.legend_dependencies()} />
      </div>
      <Cluster gap="var(--sp-1)" role="group" aria-label={m.legend_effect_kinds()}>
        {#each EFFECT_KINDS as kind (kind)}
          <Toggle size="sm" pill pressed={effects.includes(kind)} onclick={() => toggleEffect(kind)}>
            <span class="glyph" style:color={EFFECT_COLORS[kind]}>{EFFECT_ICONS[kind]}</span>
            {kind.replace("_", " ")}
          </Toggle>
        {/each}
      </Cluster>
      <div class="keys">
        {#each EDGES as edge (edge.kind)}
          <Text size="xs">
            <i class="line" style:background={EDGE_COLORS[edge.kind]}></i>
            {edge.note ? m.legend_edge_note({ kind: edge.kind, note: edge.note() }) : edge.kind}
          </Text>
        {/each}
        {#each SHAPES as shape (shape.kind)}
          <Text size="xs">
            <i class="glyph" style:color={SYNTHETIC_COLORS[shape.kind]}>{shape.glyph}</i>
            {shape.kind}
          </Text>
        {/each}
        <Text size="xs"><i class="halo"></i> {m.legend_entrypoint()}</Text>
        <Text size="xs"><i class="dead"></i> {m.legend_dead()}</Text>
        <Text size="xs"><i class="line guessed"></i> {m.legend_heuristic_edge()}</Text>
      </div>
    </Stack>
  </Disclosure>
</aside>

<style>
  .legend {
    position: absolute;
    left: var(--sp-3);
    bottom: var(--sp-3);
    z-index: 5;
    max-width: min(22rem, calc(100% - var(--sp-6)));
    max-height: 60%;
    overflow: auto;
    border: 1px solid var(--c-border);
    border-radius: var(--r-lg);
    background: var(--c-bg-elev);
  }

  :global(body.drawer-open) .legend {
    display: none;
  }

  .checks,
  .keys {
    display: grid;
    grid-template-columns: repeat(2, 1fr);
    gap: var(--sp-1) var(--sp-3);
  }

  i {
    display: inline-block;
    margin-right: var(--sp-1);
    font-style: normal;
    text-align: center;
    vertical-align: middle;
  }

  .glyph {
    width: var(--sp-4);
  }

  .line {
    width: var(--sp-4);
    height: 2px;
  }

  .guessed {
    background: var(--c-text-faint);
    opacity: 0.5;
  }

  .halo,
  .dead {
    width: var(--sp-3);
    height: var(--sp-3);
    border-radius: 50%;
  }

  .halo {
    border: 2px solid var(--c-gold);
  }

  .dead {
    background: var(--c-text-faint);
    opacity: 0.4;
  }
</style>
