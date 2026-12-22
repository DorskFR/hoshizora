<script lang="ts">
import { Badge, Card, Cluster, EmptyState, IconButton, Stack, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { TraceSummary } from "../types";
import type { TracesModel } from "./lists.svelte";
import SideList from "./SideList.svelte";

let { model, onpick }: { model: TracesModel; onpick: (t: TraceSummary) => void } = $props();
</script>

<SideList
  title={m.lists_traces_title()}
  closeLabel={m.lists_close_traces()}
  loading={model.loading && !model.rows.length}
  error={model.error}
  onclose={() => model.toggle(false)}
>
  {#snippet actions()}
    <IconButton
      icon="retry"
      label={m.lists_refresh_traces()}
      variant="ghost"
      box="sm"
      spin={model.loading}
      onclick={() => model.refresh()}
    />
  {/snippet}
  {#each model.rows as row (row.trace.trace_id)}
    <Card as="button" tap padding="sm" surface="raised" onclick={() => onpick(row.trace)}>
      <Stack gap="var(--sp-1)" align="start">
        <Cluster gap="var(--sp-2)">
          <Text weight="semibold" wrap="anywhere">{row.trace.root}</Text>
          {#if row.failed}<Badge size="xs" tone="danger">{m.lists_trace_failed()}</Badge>{/if}
        </Cluster>
        <Text variant="caption" tone="muted">{row.meta}</Text>
        <Text mono size="xs" tone="muted" wrap="anywhere">{row.trace.trace_id} · {row.when}</Text>
      </Stack>
    </Card>
  {:else}
    <EmptyState size="compact" title={m.lists_no_traces()} />
  {/each}
</SideList>
