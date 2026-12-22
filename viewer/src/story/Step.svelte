<script lang="ts">
import { shortId } from "../format";
import { EFFECT_COLORS } from "../graph/colors";
import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import { BOX_H, fitText, HELPER_ROW, type StepBox, textWidth } from "./layout";
import { clamp, effectChips, LANE_COLORS, stepPlace } from "./view";

let {
  box,
  index,
  selected,
  onpick,
  onhelpers,
  onhover,
}: {
  box: StepBox;
  index: GraphIndex;
  selected: boolean;
  onpick: (id: string) => void;
  onhelpers: () => void;
  onhover: (over: boolean) => void;
} = $props();

const step = $derived(box.step);
const color = $derived(LANE_COLORS[box.lane.kind]);
const helpers = $derived(
  step.folded.length
    ? `${box.expanded ? "▾" : "▸"} ${m.story_helpers_count({ count: step.folded.length })}`
    : "",
);
const effects = $derived(effectChips(step.effects, box.w));

function onEnter(ev: KeyboardEvent, act: () => void) {
  if (ev.key !== "Enter" && ev.key !== " ") return;
  ev.preventDefault();
  ev.stopPropagation();
  act();
}
</script>

<g transform={`translate(${box.x}, ${box.y})`}>
  <g
    class="step"
    class:compact={box.compact}
    class:selected
    class:root={step.seq === 0}
    role="button"
    tabindex="0"
    aria-label={m.story_step_aria({ seq: step.seq + 1, label: step.label })}
    onclick={() => onpick(step.node)}
    onkeydown={(ev) => onEnter(ev, () => onpick(step.node))}
    onpointerenter={() => onhover(true)}
    onpointerleave={() => onhover(false)}
  >
    <title>{index.node(step.node)?.qualified_name ?? step.node}</title>
    <rect class="box" width={box.w} height={box.h} rx={box.compact ? box.h / 2 : 8} stroke={color} />
    {#if box.compact}
      <text class="seq" x="14" y={box.h / 2 + 4}>{step.seq + 1}</text>
      <text class="label" x="34" y={box.h / 2 + 4} {@attach clamp(step.label, box.w - 46)}></text>
    {:else}
      <rect width="4" height={box.h} rx="2" fill={color} />
      <circle cx="20" cy="19" r="10" stroke={color} />
      <text class="seq" x="20" y="23" text-anchor="middle">{step.seq + 1}</text>
      <text class="label" x="38" y="23" {@attach clamp(step.label, box.w - 46)}></text>
      <text
        class="place"
        x="38"
        y="39"
        {@attach clamp(stepPlace(box, index), box.w - 46 - (helpers ? textWidth(helpers, 11) + 8 : 0))}
      ></text>
      {#each effects.chips as chip (chip.x)}
        <g class="chip" transform={`translate(${chip.x}, 46)`} style:color={EFFECT_COLORS[chip.kind]}>
          <title>{chip.title}</title>
          <rect width={chip.width} height="15" rx="7.5" />
          <text x="6" y="11">{chip.text}</text>
        </g>
      {/each}
      {#if effects.more}<text class="more" x={effects.more.x} y="57">+{effects.more.count}</text>{/if}
    {/if}
  </g>
  {#if helpers && !box.compact}
    <text
      class="helpers"
      x={box.w - 8}
      y="39"
      text-anchor="end"
      role="button"
      tabindex="0"
      aria-label={m.story_helpers_count({ count: step.folded.length })}
      aria-expanded={box.expanded}
      onclick={onhelpers}
      onkeydown={(ev) => onEnter(ev, onhelpers)}
    >
      <title>{m.story_helpers_title()}</title>
      {helpers}
    </text>
    {#if box.expanded}
      {#each step.folded as id, i (id)}
        <text
          class="helper"
          x="38"
          y={BOX_H + 10 + i * HELPER_ROW}
          role="button"
          tabindex="0"
          onclick={() => onpick(id)}
          onkeydown={(ev) => onEnter(ev, () => onpick(id))}
        >
          · {fitText(index.node(id)?.name ?? shortId(id), box.w - 50, 11)}
        </text>
      {/each}
    {/if}
  {/if}
</g>

<style>
  .step,
  .helpers,
  .helper {
    cursor: pointer;
  }

  .box {
    fill: var(--c-bg-elev);
    stroke-width: 1.2;
  }

  .step:hover .box {
    fill: var(--c-bg-elev-2);
  }

  .root .box {
    stroke-width: 2;
  }

  .selected .box {
    fill: var(--c-surface);
    stroke-width: 2.4;
  }

  .step:focus-visible,
  .helpers:focus-visible,
  .helper:focus-visible {
    outline: 2px solid var(--c-accent);
  }

  circle {
    fill: var(--c-bg);
    stroke-width: 1.2;
  }

  /* The layout measures text at these sizes, so they do not follow the font scale. */
  text {
    font-size: 11px;
    fill: var(--c-text-muted);
  }

  .seq {
    font-weight: var(--fw-bold);
  }

  .label {
    font-size: 13px;
    font-weight: var(--fw-semibold);
    fill: var(--c-text);
  }

  .compact .label {
    font-size: 12px;
  }

  .helpers {
    font-weight: var(--fw-semibold);
    fill: var(--c-accent);
  }

  .helpers:hover,
  .helper:hover {
    text-decoration: underline;
  }

  .chip rect {
    fill: color-mix(in srgb, currentcolor 12%, transparent);
    stroke: currentcolor;
  }

  .chip text,
  .more {
    font-size: 10.5px;
    font-weight: var(--fw-semibold);
  }

  .chip text {
    fill: color-mix(in srgb, currentcolor 60%, var(--c-text));
  }
</style>
