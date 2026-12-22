<script lang="ts">
import { Badge, Card, Checkbox, Disclosure, EmptyState, Stack, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import type { Insight } from "../types";
import { shortId } from "../ui/dom";
import { describe } from "./insights-view";
import type { InsightsModel } from "./lists.svelte";
import SideList from "./SideList.svelte";

const PER_GROUP = 40;
const SMALL_GROUP = 8;

let { model, store, onpick }: { model: InsightsModel; store: Store; onpick: (i: Insight) => void } =
  $props();
</script>

<SideList
  title={m.lists_insights_title()}
  closeLabel={m.lists_close_insights()}
  loading={model.loading}
  error={model.error}
  onclose={() => model.toggle(false)}
>
  {#if model.hidden}
    <Checkbox
      size="sm"
      bind:checked={model.showTests}
      label={model.showTests
        ? m.lists_include_tests()
        : m.lists_include_tests_hidden({ count: model.hidden })}
    />
  {/if}
  {#each model.groups as group, i (group.kind)}
    <Disclosure
      open={i === 0 || group.items.length <= SMALL_GROUP}
      chevron="start"
      size="compact"
      flush
    >
      {#snippet header()}
        {group.label}
        <Badge size="xs" tone={group.tone} numeric>{group.items.length}</Badge>
      {/snippet}
      <Stack gap="var(--sp-2)" style="padding-top: var(--sp-2)">
        {#each group.items.slice(0, PER_GROUP) as insight, j (j)}
          {@const node = store.index.node(insight.node)}
          <Card as="button" tap padding="sm" surface="raised" onclick={() => onpick(insight)}>
            <Stack gap="var(--sp-1)" align="start">
              <Text weight="semibold" wrap="anywhere">{node?.name ?? shortId(insight.node)}</Text>
              {#if node?.file}
                <Text mono size="xs" tone="muted" wrap="anywhere">{node.file}</Text>
              {/if}
              <Text variant="caption" tone="muted" wrap="anywhere">{describe(insight)}</Text>
            </Stack>
          </Card>
        {/each}
        {#if group.items.length > PER_GROUP}
          <Text variant="caption" tone="muted">
            {m.lists_more({ count: group.items.length - PER_GROUP })}
          </Text>
        {/if}
      </Stack>
    </Disclosure>
  {:else}
    <EmptyState
      size="compact"
      title={model.all.length ? m.lists_all_in_tests() : m.lists_no_findings()}
    />
  {/each}
</SideList>
