<script lang="ts">
import { EDGE_COLORS } from "../graph/colors";
import { m } from "../paraglide/messages.js";
import Step from "./Step.svelte";
import type { StoryModel } from "./story.svelte";
import { clamp, LANE_COLORS, LANE_HINT, linkTitle } from "./view";

let { model, onpick }: { model: StoryModel; onpick: (id: string) => void } = $props();

const CLICK_SLOP = 4;
let hovered = $state<string | null>(null);
let drag: { x: number; y: number; moved: boolean } | null = null;
let panning = $state(false);

function onwheel(ev: WheelEvent) {
  ev.preventDefault();
  if (ev.ctrlKey || ev.metaKey) {
    const r = (ev.currentTarget as Element).getBoundingClientRect();
    model.zoomBy(Math.exp(-ev.deltaY * 0.0025), ev.clientX - r.left, ev.clientY - r.top);
  } else if (ev.shiftKey) model.pan(-ev.deltaY, 0);
  else model.pan(-ev.deltaX, -ev.deltaY);
}

/** The browser makes a wheel handler passive unless it is told not to. */
function wheel(el: SVGSVGElement) {
  el.addEventListener("wheel", onwheel, { passive: false });
  return () => el.removeEventListener("wheel", onwheel);
}

function onpointermove(ev: PointerEvent) {
  if (!drag) return;
  const dx = ev.clientX - drag.x;
  const dy = ev.clientY - drag.y;
  if (!drag.moved && Math.hypot(dx, dy) < CLICK_SLOP) return;
  drag = { x: ev.clientX, y: ev.clientY, moved: true };
  panning = true;
  model.pan(dx, dy);
}

function onpointerup() {
  panning = false;
  // The click that ends a drag comes after this event and must still see it.
  setTimeout(() => {
    drag = null;
  });
}

function pick(id: string) {
  if (!drag?.moved) onpick(id);
}

const touches = (link: { from: string; to: string }) =>
  link.from === hovered || link.to === hovered;
</script>

<svelte:window {onpointermove} {onpointerup} onpointercancel={onpointerup} />

<div class="stage" bind:clientWidth={model.width} bind:clientHeight={model.height}>
  <svg
    class:panning
    class:hovering={hovered !== null}
    role="group"
    aria-label={m.story_diagram()}
    onpointerdown={(ev) => {
      if (ev.button === 0) drag = { x: ev.clientX, y: ev.clientY, moved: false };
    }}
    {@attach wheel}
  >
    <defs>
      {#each Object.entries(EDGE_COLORS) as [kind, color] (kind)}
        <marker
          id={`story-arrow-${kind}`}
          viewBox="0 0 10 10"
          refX="9"
          refY="5"
          markerWidth="8"
          markerHeight="8"
          markerUnits="userSpaceOnUse"
          orient="auto"
        >
          <path d="M0 0 L10 5 L0 10 z" fill={color} />
        </marker>
      {/each}
    </defs>
    {#if model.layout}
      {@const layout = model.layout}
      <g transform={`translate(${model.x}, ${model.y}) scale(${model.scale})`}>
        {#each layout.lanes as lane (lane.id)}
          <rect class="lane" x={lane.x + 6} width={lane.w - 12} height={layout.height} rx="10" />
          <line
            class="lifeline"
            x1={lane.cx}
            x2={lane.cx}
            y2={layout.height}
            stroke={LANE_COLORS[lane.kind]}
          />
        {/each}
        {#each layout.arrows as arrow, i (i)}
          <path
            class="link"
            class:detached={arrow.link.detached}
            class:guessed={arrow.link.confidence === "name"}
            class:hot={touches(arrow.link)}
            d={arrow.points.map(([x, y], n) => `${n ? "L" : "M"}${x} ${y}`).join(" ")}
            stroke={EDGE_COLORS[arrow.link.kind]}
            marker-end={`url(#story-arrow-${arrow.link.kind})`}
          >
            <title>{linkTitle(arrow.link)}</title>
          </path>
        {/each}
        {#each layout.boxes as box (box.step.node)}
          <Step
            {box}
            index={model.index}
            selected={box.step.node === model.selected}
            onpick={pick}
            onhelpers={() => model.toggleHelpers(box.step.node)}
            onhover={(over) => {
              hovered = over ? box.step.node : null;
            }}
          />
        {/each}
        {#each layout.arrows as arrow, i (i)}
          {#if arrow.label && arrow.link.label}
            <text
              class="link-label"
              class:hot={touches(arrow.link)}
              x={arrow.label.x}
              y={arrow.label.y}
              text-anchor={arrow.label.anchor}
              style:--edge={EDGE_COLORS[arrow.link.kind]}
              {@attach clamp(arrow.link.label, Math.max(40, arrow.label.maxW))}
            ></text>
          {/if}
        {/each}
      </g>
    {/if}
  </svg>
  {#if model.layout}
    <div class="lanes">
      {#each model.layout.lanes as lane (lane.id)}
        <div
          class="head"
          title={lane.label}
          style:left={`${model.x + (lane.x + 6) * model.scale}px`}
          style:width={`${(lane.w - 12) * model.scale}px`}
        >
          <i style:background={LANE_COLORS[lane.kind]}></i>
          <b>{lane.label}</b>
          <span>{LANE_HINT[lane.kind]()}</span>
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .stage {
    position: relative;
    flex: 1;
    overflow: hidden;
  }

  :global(body.resizing) .stage {
    pointer-events: none;
  }

  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    cursor: grab;
    user-select: none;
    touch-action: none;
  }

  .panning {
    cursor: grabbing;
  }

  .lane {
    fill: color-mix(in srgb, var(--c-text) 2%, transparent);
  }

  .lifeline {
    stroke-dasharray: 2 6;
    opacity: 0.35;
  }

  .link {
    fill: none;
    stroke-width: 1.8;
    stroke-linejoin: round;
    transition: opacity var(--dur-fast);
  }

  .detached {
    stroke-dasharray: 6 4;
  }

  .guessed {
    opacity: 0.4;
  }

  .hovering .link:not(.hot),
  .hovering .link-label:not(.hot) {
    opacity: 0.15;
  }

  .link.hot {
    stroke-width: 2.6;
  }

  .link-label {
    font-size: 11.5px;
    font-weight: var(--fw-semibold);
    fill: color-mix(in srgb, var(--edge) 60%, var(--c-text));
    stroke: var(--c-bg);
    stroke-width: 4px;
    stroke-linejoin: round;
    paint-order: stroke;
  }

  .lanes {
    position: absolute;
    inset: 0 0 auto;
    height: 44px;
    pointer-events: none;
    background: linear-gradient(to bottom, var(--c-bg) 70%, transparent);
  }

  .head {
    position: absolute;
    top: var(--sp-1);
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    height: 34px;
    padding: 0 var(--sp-2);
    overflow: hidden;
    border: 1px solid var(--c-border);
    border-radius: var(--r-md);
    background: var(--c-bg-elev);
    font-size: var(--fs-xs);
    white-space: nowrap;
  }

  .head i {
    flex: none;
    width: var(--sp-2);
    height: var(--sp-2);
    border-radius: 50%;
  }

  .head b,
  .head span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .head span {
    flex-shrink: 20;
    color: var(--c-text-muted);
  }
</style>
