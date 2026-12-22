<script lang="ts">
import { onMount } from "svelte";
import { m } from "../paraglide/messages.js";
import { clampPanelWidth, NARROW, storedWidth, storeWidth, toggledWidth } from "./width";

const STEP = 40;
const RIGHT_MARGIN = 10;

let width = $state(NARROW);
let dragging = $state(false);

function set(px: number) {
  width = clampPanelWidth(px, innerWidth);
  document.documentElement.style.setProperty("--panel-w", `${width}px`);
}

function settle(px: number) {
  set(px);
  storeWidth(width);
}

const at = (ev: PointerEvent) => innerWidth - ev.clientX - RIGHT_MARGIN;

onMount(() => set(storedWidth()));

$effect(() => {
  document.body.classList.toggle("resizing", dragging);
});
</script>

<svelte:window onresize={() => set(storedWidth())} />

<!-- A focusable separator is the ARIA pattern for a splitter; Svelte takes it for static. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="resizer"
  role="separator"
  aria-orientation="vertical"
  aria-label={m.resize_label()}
  aria-valuenow={width}
  title={m.resize_title()}
  tabindex="0"
  onpointerdown={(ev) => {
    dragging = true;
    ev.currentTarget.setPointerCapture(ev.pointerId);
  }}
  onpointermove={(ev) => dragging && set(at(ev))}
  onpointerup={(ev) => {
    if (dragging) settle(at(ev));
    dragging = false;
  }}
  onpointercancel={() => {
    dragging = false;
  }}
  ondblclick={() => settle(toggledWidth(storedWidth(), innerWidth))}
  onkeydown={(ev) => {
    if (ev.key !== "ArrowLeft" && ev.key !== "ArrowRight") return;
    ev.preventDefault();
    settle(storedWidth() + (ev.key === "ArrowLeft" ? STEP : -STEP));
  }}
></div>

<style>
  .resizer {
    position: absolute;
    inset: 0 auto 0 calc(-1 * var(--sp-2));
    z-index: 2;
    width: var(--sp-2);
    cursor: col-resize;
  }

  .resizer::after {
    content: "";
    position: absolute;
    top: 50%;
    left: 25%;
    width: 50%;
    height: var(--sp-12);
    translate: 0 -50%;
    border-radius: var(--r-pill);
    background: var(--c-border-strong);
  }

  .resizer:hover::after,
  .resizer:focus-visible::after,
  :global(body.resizing) .resizer::after {
    background: var(--c-accent);
  }

  @media (max-width: 1023px) {
    .resizer {
      display: none;
    }
  }
</style>
