<script lang="ts">
import { Button, Heading, Stack, Text } from "@dorsk/tsumikit";
import { shortId } from "../format";
import { m } from "../paraglide/messages.js";
import type { Edge } from "../types";
import { edgeDetail, listedEdges } from "./node-view";

let {
  title,
  edges,
  other,
  onpick,
}: {
  title: string;
  edges: Edge[];
  other: (e: Edge) => string;
  onpick: (id: string) => void;
} = $props();

const listed = $derived(listedEdges(edges));
</script>

{#if listed.count}
  <Stack gap="var(--sp-1)">
    <Heading level={4} size="xs">{m.panel_edges_heading({ title, count: listed.count })}</Heading>
    <ul>
      {#each listed.shown as edge, i (i)}
        <li>
          <Text variant="eyebrow" tone="muted">{edge.kind}</Text>
          <Button variant="link" size="sm" onclick={() => onpick(other(edge))}>
            <Text mono wrap="anywhere">{shortId(other(edge))}</Text>
          </Button>
          <Text variant="caption" tone="muted">{edgeDetail(edge)}</Text>
        </li>
      {/each}
    </ul>
  </Stack>
{/if}

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--sp-1) var(--sp-2);
    padding: var(--sp-1) 0;
    border-top: 1px solid var(--c-border);
  }
</style>
