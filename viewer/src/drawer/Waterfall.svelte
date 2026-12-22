<script lang="ts">
import { Text } from "@dorsk/tsumikit";
import { fmtMs } from "../format";
import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import { waterfall } from "../runtime/tracker";
import type { TraceSummary } from "../types";

let {
  trace,
  index,
  onpick,
}: { trace: TraceSummary; index: GraphIndex; onpick: (id: string) => void } = $props();

const LABEL_W = 240;
const DURATION_W = 80;
const ROW_H = 22;
const MIN_W = 600;

let available = $state(0);
const wf = $derived(waterfall(trace.spans));
const width = $derived(Math.max(MIN_W, available));
const barsW = $derived(width - LABEL_W - DURATION_W);

function clip(s: string, n: number): string {
  return s.length > n ? `${s.slice(0, n - 1)}…` : s;
}
</script>

<div class="scroll" bind:clientWidth={available}>
  <svg {width} height={wf.rows.length * ROW_H + 10} role="img" aria-label={m.drawer_waterfall_label()}>
    {#each wf.rows as row, i (row.span.span_id)}
      {@const y = i * ROW_H + 4}
      {@const x = LABEL_W + (row.offsetMs / wf.totalMs) * barsW}
      {@const w = Math.max(2, (row.durationMs / wf.totalMs) * barsW)}
      {@const id = row.span.node}
      {@const name = (id ? index.node(id)?.name : null) ?? row.span.name}
      <g
        role="button"
        tabindex="0"
        aria-label={`${row.span.service} · ${name}`}
        onclick={() => id && onpick(id)}
        onkeydown={(ev) => ev.key === "Enter" && id && onpick(id)}
      >
        <title>{row.span.name}
{m.drawer_span_timing({
            duration: fmtMs(row.durationMs),
            percent: (row.waitRatio * 100).toFixed(0),
          })}</title>
        <text class="label" x={8 + row.depth * 12} y={y + 15}>
          {clip(`${row.span.service} · ${name}`, 32 - row.depth)}
        </text>
        <rect class="bar {row.span.error ? 'error' : row.span.kind}" {x} y={y + 4} width={w} height={ROW_H - 8} rx="3" />
        {#if row.waitRatio > 0}
          <rect
            class="wait"
            x={x + w * (1 - row.waitRatio)}
            y={y + 4}
            width={w * row.waitRatio}
            height={ROW_H - 8}
            rx="3"
          />
        {/if}
        <text class="duration" x={x + w + 6} y={y + 15}>{fmtMs(row.durationMs)}</text>
      </g>
    {/each}
  </svg>
</div>
<Text as="p" variant="caption" tone="muted">{m.drawer_waterfall_hint()}</Text>

<style>
  .scroll {
    overflow-x: auto;
  }

  text {
    font-size: var(--fs-xs);
  }

  .label {
    fill: var(--c-text);
  }

  .duration {
    fill: var(--c-text-muted);
  }

  g {
    cursor: pointer;
  }

  g:hover .bar,
  g:focus-visible .bar {
    stroke: var(--c-text);
  }

  .bar {
    fill: var(--c-violet);
  }

  .bar.client {
    fill: var(--c-teal);
  }

  .bar.server {
    fill: var(--c-blue);
  }

  .bar.error {
    fill: var(--c-red);
  }

  .wait {
    fill: var(--c-bg);
    opacity: 0.55;
    pointer-events: none;
  }
</style>
