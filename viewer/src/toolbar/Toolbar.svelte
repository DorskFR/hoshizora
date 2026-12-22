<script lang="ts">
import { Badge, Button, Dot, IconButton, Select, Text, ThemePicker } from "@dorsk/tsumikit";
import type { Level } from "../graph/lod";
import { m } from "../paraglide/messages.js";
import type { HeatMetric } from "../state";
import Brand from "./Brand.svelte";
import Search from "./Search.svelte";
import type { ToolbarModel } from "./toolbar.svelte";

let {
  model,
  project,
  onhome,
  onflows,
  onpick,
  onstory,
  onruntime,
  onheat,
  oninsights,
  ontraces,
  onfit,
}: {
  model: ToolbarModel;
  project: string | null;
  onhome: (() => void) | null;
  onflows: () => void;
  onpick: (id: string) => void;
  onstory: (id: string) => void;
  onruntime: (on: boolean) => void;
  onheat: (metric: HeatMetric) => void;
  oninsights: () => void;
  ontraces: () => void;
  onfit: () => void;
} = $props();

type SelectEvent = Event & { currentTarget: HTMLSelectElement };
let search = $state<{ focus(): void } | null>(null);

export function focusSearch() {
  search?.focus();
}
</script>

<header class="toolbar">
  <Brand {onhome} />
  {#if project}<span class="project"><Badge truncate>{project}</Badge></span>{/if}
  <Button variant="primary" title={m.toolbar_flows_title()} onclick={onflows}>
    {m.toolbar_flows()}
  </Button>
  <Search bind:this={search} model={model.search} {onpick} {onstory} />
  <div class="tools">
    <Select
      
      width="auto"
      aria-label={m.toolbar_level_label()}
      value={model.level}
      onchange={(ev: SelectEvent) => model.setLevel(ev.currentTarget.value as Level)}
      options={[
        { value: "packages", label: m.toolbar_level_packages() },
        { value: "files", label: m.toolbar_level_files() },
        { value: "functions", label: m.toolbar_level_functions() },
      ]}
    />
    {#if model.mode !== "explore"}
      <Badge
        tone="warn"
        removable
        actionLabel={m.toolbar_exit_mode()}
        onremove={() => model.leaveMode()}
    >
        {model.mode === "flow" ? m.toolbar_mode_story() : m.toolbar_mode_impact()}
      </Badge>
    {/if}
    <span class="status" aria-live="polite">
      <Text size="xs" tone="muted" truncate>{model.status}</Text>
    </span>
    <Button pressed={model.runtimeOn} onclick={() => onruntime(!model.runtimeOn)}>
      <Dot color={model.connected ? "var(--c-green)" : "var(--c-text-faint)"} glow={model.connected} />
      {m.toolbar_live()}
    </Button>
    <Select
      
      width="auto"
      aria-label={m.toolbar_heat_label()}
      bind:value={model.heat}
      onchange={() => onheat(model.heat)}
      options={[
        { value: "off", label: m.toolbar_heat_off() },
        { value: "self", label: m.toolbar_heat_self() },
        { value: "rate", label: m.toolbar_heat_rate() },
        { value: "p95", label: m.toolbar_heat_p95() },
      ]}
    />
    <Button variant="ghost" onclick={oninsights}>{m.toolbar_insights()}</Button>
    <Button variant="ghost" onclick={ontraces}>{m.toolbar_traces()}</Button>
    <IconButton emoji="⤢" label={m.toolbar_fit_label()} variant="ghost" onclick={onfit} />
    <span class="fps" aria-label={m.toolbar_fps_label()}>
      <Text numeric nowrap size="xs" tone="muted">
        {model.fps === null ? m.toolbar_fps_unknown() : m.toolbar_fps({ fps: model.fps })}
      </Text>
    </span>
    <span class="theme-picker"><ThemePicker box="md" placement="bottom-end" /></span>
  </div>
</header>

<style>
  .toolbar {
    position: absolute;
    inset: 0 0 auto;
    z-index: 10;
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: var(--bar-h);
    padding: 0 var(--sp-3);
    border-bottom: 1px solid var(--c-border);
    background: var(--c-bg-elev);
  }

  .toolbar > :global(*),
  .tools > :global(*) {
    flex-shrink: 0;
  }

  .project {
    max-width: 14rem;
  }

  .toolbar .tools {
    display: flex;
    flex: 1 0 auto;
    align-items: center;
    gap: var(--sp-2);
  }

  /* Takes what is left and never makes the bar wider. */
  .tools .status {
    display: flex;
    flex: 1 1 0;
    justify-content: flex-end;
    width: 0;
    min-width: 0;
  }

  .theme-picker {
    display: inline-flex;
    flex: none;
  }

  @media (max-width: 1023px) {
    .toolbar {
      flex-wrap: wrap;
      align-content: center;
      gap: var(--sp-1) var(--sp-2);
      padding: var(--sp-1) var(--sp-2);
    }

    .tools .status,
    .fps {
      display: none;
    }

    .project {
      max-width: 28vw;
    }

    .toolbar .tools {
      flex: 1 1 100%;
      min-width: 0;
      overflow-x: auto;
      scrollbar-width: none;
    }
  }
</style>
