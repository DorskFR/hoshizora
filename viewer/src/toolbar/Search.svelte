<script lang="ts">
import { Badge, Button, Card, Checkbox, Input, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { SearchModel } from "./search.svelte";

let {
  model,
  onpick,
  onstory,
}: {
  model: SearchModel;
  onpick: (id: string) => void;
  onstory: (id: string) => void;
} = $props();

let root = $state<HTMLElement | null>(null);
let field = $state<HTMLInputElement | null>(null);

export function focus() {
  field?.focus();
}

function choose(act: (id: string) => void, id: string) {
  model.clear();
  act(id);
}

function onkeydown(ev: KeyboardEvent) {
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
    ev.preventDefault();
    model.move(ev.key === "ArrowDown" ? 1 : -1);
  } else if (ev.key === "Enter") {
    const hit = model.chosen();
    if (hit) choose(ev.shiftKey && hit.hasStory ? onstory : onpick, hit.id);
  } else if (ev.key === "Escape") {
    ev.stopPropagation();
    model.open = false;
    field?.blur();
  }
}
</script>

<svelte:document
  onclick={(ev) => {
    if (!root?.contains(ev.target as Node)) model.open = false;
  }}
/>

<div class="search-wrap" bind:this={root}>
  <Input
    type="search"
    icon="search"
    autocomplete="off"
    bind:el={field}
    bind:value={model.query}
    placeholder={m.toolbar_search_placeholder()}
    aria-label={m.toolbar_search_label()}
    aria-controls="search-results"
    oninput={() => model.typed()}
    {onkeydown}
  />
  {#if model.open}
    <div class="results" id="search-results">
      <ul aria-label={m.toolbar_search_label()}>
        {#each model.hits as hit, i (hit.id)}
          <li class:active={i === model.active}>
            <div class="pick">
              <Card as="button" row padding="sm" onclick={() => choose(onpick, hit.id)}>
                <span class="hit">
                <Text variant="eyebrow" tone="muted">{hit.kind}</Text>
                <Text weight="semibold" wrap="anywhere">{hit.name}</Text>
                {#if hit.entrypoint}<Badge size="xs" tone="warn">{hit.entrypoint}</Badge>{/if}
                <Text mono size="xs" tone="muted" wrap="anywhere">{hit.where}</Text>
              </span>
              </Card>
            </div>
            {#if hit.hasStory}
              <Button size="sm" title={m.toolbar_story_title()} onclick={() => choose(onstory, hit.id)}>
                {m.toolbar_story()}
              </Button>
            {/if}
          </li>
        {:else}
          <li><Text tone="muted">{m.toolbar_no_matches()}</Text></li>
        {/each}
      </ul>
      {#if model.hidden}
        <Checkbox
          size="sm"
          bind:checked={model.showTests}
          label={model.showTests
            ? m.toolbar_include_tests()
            : m.toolbar_include_tests_hidden({ count: model.hidden })}
        />
      {/if}
    </div>
  {/if}
</div>

<style>
  :global(.toolbar) > .search-wrap {
    position: relative;
    flex: 0 1 24rem;
    min-width: 0;
  }

  .results {
    position: absolute;
    top: calc(100% + var(--sp-1));
    left: 0;
    z-index: 20;
    display: grid;
    gap: var(--sp-2);
    width: max(100%, 32rem);
    max-height: 70vh;
    padding: var(--sp-2);
    overflow: auto;
    border: 1px solid var(--c-border);
    border-radius: var(--r-md);
    background: var(--c-bg-elev);
    box-shadow: var(--surface-shadow);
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
    border-radius: var(--r-sm);
  }

  .active {
    background: var(--c-bg-elev-2);
  }

  .pick {
    flex: 1 1 0;
    min-width: 0;
  }

  .hit {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 var(--sp-2);
    text-align: left;
  }

  @media (max-width: 1023px) {
    :global(.toolbar) > .search-wrap {
      position: static;
      flex: 1 1 0;
    }

    .results {
      top: calc(100% - var(--sp-1));
      left: var(--sp-2);
      right: var(--sp-2);
      width: auto;
    }
  }
</style>
