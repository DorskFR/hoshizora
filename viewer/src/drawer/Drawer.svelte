<script lang="ts">
import { Button, Cluster, Heading, IconButton, Slider, Stack, Text } from "@dorsk/tsumikit";
import { fmtMs, shortId } from "../format";
import { m } from "../paraglide/messages.js";
import { waterfall } from "../runtime/tracker";
import type { Store } from "../state";
import { type DrawerModel, groupAffected } from "./drawer.svelte";
import Waterfall from "./Waterfall.svelte";

let { model, store, onreplay }: { model: DrawerModel; store: Store; onreplay: () => void } =
  $props();

const nameOf = (id: string) => store.index.node(id)?.name ?? shortId(id);
const pick = (id: string) => store.select(id);

const title = $derived.by(() => {
  const v = model.view;
  if (!v) return "";
  if (v.kind === "impact")
    return m.drawer_impact_title({
      name: nameOf(v.impact.target),
      affected: v.impact.affected.length,
      entrypoints: v.impact.entrypoints.length,
    });
  return m.drawer_trace_title({
    id: v.trace.trace_id,
    root: v.trace.root ?? "",
    duration: fmtMs(waterfall(v.trace.spans).totalMs),
    count: v.trace.spans.length,
  });
});

$effect(() => {
  document.body.classList.toggle("drawer-open", model.view !== null);
});
</script>

{#if model.view}
  {@const view = model.view}
  <section class="drawer" aria-label={m.drawer_label()}>
    <header>
      <div class="title"><Heading level={2} size="sm" wrap="anywhere">{title}</Heading></div>
      {#if view.kind === "trace"}
        <Cluster gap="var(--sp-2)">
          <Button size="sm" onclick={onreplay}>{m.main_replay()}</Button>
          <Slider
            bind:value={model.speed}
            min={0.1}
            max={4}
            step={0.1}
            width="8rem"
            aria-label={m.main_replay_speed()}
          />
          <Text numeric size="xs">{model.speed.toFixed(1)}×</Text>
        </Cluster>
      {/if}
      <IconButton icon="x" label={m.drawer_close()} variant="ghost" onclick={() => model.hide()} />
    </header>
    <div class="body">
      {#if view.kind === "trace"}
        <Waterfall trace={view.trace} index={store.index} onpick={pick} />
      {:else if view.impact.entrypoints.length}
        {#each groupAffected(view.impact.entrypoints) as group (group.kind)}
          <Stack gap="var(--sp-1)">
            <Heading level={3} size="xs">{group.label} ({group.entries.length})</Heading>
            {#each group.entries as entry (entry.node)}
              <div class="entry">
                <Button variant="link" size="sm" onclick={() => pick(entry.node)}>
                  <Text weight="semibold">{nameOf(entry.node)}</Text>
                </Button>
                <div class="path">
                  {#each entry.path as id, i (i)}
                    {#if i > 0}<Text tone="faint">→</Text>{/if}
                    <Button variant="link" size="sm" onclick={() => pick(id)}>
                      <Text mono size="xs">{nameOf(id)}</Text>
                    </Button>
                  {/each}
                </div>
              </div>
            {/each}
          </Stack>
        {/each}
      {:else}
        <Text as="p" tone="muted">
          {view.impact.affected.length ? m.drawer_impact_unreachable() : m.drawer_impact_none()}
        </Text>
      {/if}
    </div>
  </section>
{/if}

<style>
  .drawer {
    position: absolute;
    left: var(--sp-3);
    right: calc(var(--panel-w, 420px) + var(--sp-5));
    bottom: var(--sp-3);
    z-index: 6;
    display: flex;
    flex-direction: column;
    max-height: 38%;
    border: 1px solid var(--c-border);
    border-radius: var(--r-lg);
    background: var(--c-bg-elev);
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-2) var(--sp-2) var(--sp-4);
    border-bottom: 1px solid var(--c-border);
  }

  .title {
    flex: 1 1 14rem;
    min-width: 0;
  }

  .body {
    display: grid;
    gap: var(--sp-4);
    min-height: 0;
    padding: var(--sp-3) var(--sp-4);
    overflow: auto;
  }

  .entry {
    padding: var(--sp-1) 0;
    border-top: 1px solid var(--c-border);
  }

  .path {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: var(--sp-1);
  }

  @media (max-width: 1023px) {
    .drawer {
      left: var(--sp-2);
      right: var(--sp-2);
      bottom: var(--sp-2);
      max-height: 60%;
    }
  }
</style>
