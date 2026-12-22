<script lang="ts">
import { Text } from "@dorsk/tsumikit";
import { fmtMs } from "../format";
import type { GraphIndex } from "../graph/query";
import { m } from "../paraglide/messages.js";
import type { TickerModel } from "./ticker.svelte";

let { model, index }: { model: TickerModel; index: GraphIndex } = $props();
</script>

{#if model.on}
  <ul class="ticker" aria-label={m.main_recent_spans()}>
    {#each model.spans as span (`${span.trace_id}${span.span_id}`)}
      <li>
        <Text size="xs" truncate tone={span.error ? "danger" : "inherit"}>
          <b>{span.service}</b> · {(span.node && index.node(span.node)?.name) || span.name}
          {fmtMs((span.end_unix_nanos - span.start_unix_nanos) / 1e6)}
        </Text>
      </li>
    {:else}
      <li><Text size="xs" tone="muted">{m.main_waiting_for_spans()}</Text></li>
    {/each}
  </ul>
{/if}

<style>
  .ticker {
    position: absolute;
    top: calc(var(--bar-h) + var(--sp-2));
    left: var(--sp-3);
    z-index: 5;
    width: min(20rem, calc(100% - var(--sp-6)));
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    list-style: none;
    border: 1px solid var(--c-border);
    border-radius: var(--r-md);
    background: var(--c-bg-elev);
  }

  :global(body.story-open) .ticker {
    visibility: hidden;
  }

  li {
    display: flex;
    min-width: 0;
  }
</style>
