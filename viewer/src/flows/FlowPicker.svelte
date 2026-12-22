<script lang="ts">
import {
  Badge,
  Button,
  Card,
  Checkbox,
  Cluster,
  Heading,
  IconButton,
  Input,
  Modal,
  Text,
} from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import { baseOf } from "./entrypoints";
import type { PickerModel } from "./picker.svelte";

let {
  model,
  onstory,
  oninspect,
}: {
  model: PickerModel;
  onstory: (id: string) => void;
  oninspect: (id: string) => void;
} = $props();

let field = $state<HTMLInputElement | null>(null);

$effect(() => {
  if (model.open) field?.select();
});

function choose(act: (id: string) => void, id: string | null) {
  if (!id) return;
  model.open = false;
  act(id);
}
</script>

<Modal bind:open={model.open} title={m.entry_heading()} size="xl" class="flow-picker">
  {#snippet body()}
    <div class="picker">
      <Text as="p" tone="muted">{m.entry_intro()}</Text>
      <Cluster gap="var(--sp-3)">
        <div class="filter">
          <Input
            type="search"
            icon="search"
            autofocus
            bind:el={field}
            bind:value={model.query}
            placeholder={m.entry_filter_placeholder()}
            aria-label={m.entry_filter_aria()}
            onenter={() => choose(onstory, model.first())}
          />
        </div>
        <Checkbox size="sm" bind:checked={model.exports} label={m.entry_toggle_exports()} />
        <Checkbox size="sm" bind:checked={model.tests} label={m.entry_toggle_tests()} />
        <Text variant="caption" tone="muted" aria-live="polite">
          {m.entry_count({ count: model.total })}{model.tests ? "" : ` · ${m.entry_tests_hidden()}`}
        </Text>
      </Cluster>
      <div class="groups">
        {#each model.shown as { group, count, sections, cut } (group.key)}
          <section aria-label={group.title()}>
            <Cluster gap="var(--sp-2)">
              <Heading level={3} size="sm">{group.title()}</Heading>
              <Badge size="xs" numeric>{count}</Badge>
            </Cluster>
            <Text as="p" variant="caption" tone="muted">{group.hint()}</Text>
            {#each sections as section, i (i)}
              {#if section.dir}
                <Text as="div" mono size="xs" tone="faint" wrap="anywhere">{section.dir}</Text>
              {/if}
              <ul>
                {#each section.rows as row (row.node.id)}
                  <li>
                    <div class="pick">
                      <Card
                        as="button"
                        row
                        padding="sm"
                        aria-label={m.entry_open_story_title({ name: row.node.qualified_name })}
                        onclick={() => choose(onstory, row.node.id)}
                      >
                        <span class="row">
                        <Text mono={group.key === "http"} wrap="anywhere">{row.title}</Text>
                        <Text mono size="xs" tone="muted" wrap="anywhere">
                          {group.key === "http" ? row.where : baseOf(row.node.file)}
                        </Text>
                      </span>
                      </Card>
                    </div>
                    <IconButton
                      icon="info"
                      box="sm"
                      variant="ghost"
                      label={m.entry_inspect_title()}
                      onclick={() => choose(oninspect, row.node.id)}
                    />
                  </li>
                {/each}
              </ul>
            {:else}
              <Text as="p" variant="caption" tone="muted">{m.entry_no_match()}</Text>
            {/each}
            {#if cut}
              <Button variant="link" size="sm" onclick={() => model.showWhole(group.key)}>
                {m.entry_show_all({ count })}
              </Button>
            {/if}
          </section>
        {/each}
      </div>
    </div>
  {/snippet}
</Modal>

<style>
  .picker {
    display: grid;
    gap: var(--sp-3);
  }

  .filter {
    flex: 1 1 16rem;
    min-width: 0;
  }

  .pick {
    flex: 1 1 0;
    min-width: 0;
  }

  .groups {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(18rem, 100%), 1fr));
    gap: var(--sp-5);
    align-items: start;
  }

  section {
    display: grid;
    gap: var(--sp-1);
    min-width: 0;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--sp-2);
    align-items: baseline;
    text-align: left;
  }
</style>
