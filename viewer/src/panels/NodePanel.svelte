<script lang="ts">
import {
  Badge,
  Button,
  Callout,
  Cluster,
  EmptyState,
  Heading,
  IconButton,
  KeyValue,
  Metric,
  Stack,
  Text,
} from "@dorsk/tsumikit";
import { EFFECT_COLORS, EFFECT_ICONS } from "../graph/colors";
import { m } from "../paraglide/messages.js";
import type { Store } from "../state";
import EdgeList from "./EdgeList.svelte";
import type { NodeModel } from "./node.svelte";
import {
  agentQuery,
  editorHref,
  effectDetail,
  facts,
  hasStory,
  location,
  statTiles,
  transitiveOnly,
} from "./node-view";
import Section from "./Section.svelte";
import Source from "./Source.svelte";

let {
  model,
  store,
  onstory,
  onimpact,
  onflows,
}: {
  model: NodeModel;
  store: Store;
  onstory: (id: string) => void;
  onimpact: (id: string) => void;
  onflows: () => void;
} = $props();

const pick = (id: string) => store.select(id);

async function copyQuery(id: string) {
  const cmd = agentQuery(id, store.mode === "impact");
  try {
    await navigator.clipboard.writeText(cmd);
    store.status(m.panel_copied({ cmd }));
  } catch {
    store.status(cmd);
  }
}
</script>

{#snippet title(kind: string, name: string)}
  <Badge size="sm" mono uppercase>{kind}</Badge>
  <Heading level={2} size="lg" wrap="anywhere">{name}</Heading>
{/snippet}

<section class="node-panel" class:is-empty={model.empty} aria-label={m.panel_node_details()}>
  {#if !model.empty}
    <div class="close">
      <IconButton icon="x" label={m.panel_close()} variant="ghost" onclick={() => store.select(null)} />
    </div>
  {/if}
  <div class="body">
    {#if model.empty}
      <EmptyState title={m.panel_empty_lead()} description={m.panel_empty_story_hint()}>
        {#snippet action()}
          <Stack gap="var(--sp-3)" align="center">
            <Button variant="primary" size="lg" onclick={onflows}>{m.panel_browse_flows()}</Button>
            <Text variant="caption" tone="muted">{m.panel_empty_search_hint()}</Text>
          </Stack>
        {/snippet}
      </EmptyState>
    {:else if model.loading}
      <EmptyState loading title={m.panel_loading()} size="compact" />
    {:else if model.error}
      <Callout tone="danger">{m.panel_load_error({ error: model.error })}</Callout>
    {:else if model.container}
      {@const c = model.container}
      <Stack gap="var(--sp-3)">
        <header>
          {@render title(c.node.kind, c.node.name)}
          <Text as="div" mono size="xs" tone="muted" wrap="anywhere">{c.node.qualified_name}</Text>
        </header>
        <Cluster gap="var(--sp-2)">
          <Button size="sm" onclick={() => store.toggleExpanded(c.node.id)}>
            {c.expanded ? m.panel_collapse_in_map() : m.panel_expand_in_map()}
          </Button>
        </Cluster>
        <Heading level={3} size="xs">{m.panel_children_count({ count: c.count })}</Heading>
        <ul>
          {#each c.children as child (child.id)}
            <li>
              <Text variant="eyebrow" tone="muted">{child.kind}</Text>
              <Button variant="link" size="sm" onclick={() => pick(child.id)}>{child.name}</Button>
            </li>
          {/each}
        </ul>
      </Stack>
    {:else if model.detail}
      {@const d = model.detail}
      {@const n = d.node}
      {@const f = n.function}
      {@const route = store.index.in.get(n.id)?.find((e) => e.kind === "handles")}
      {@const editor = editorHref(n, store.graph.meta.root)}
      {@const direct = n.effects.direct}
      {@const viaCallees = transitiveOnly(n)}
      <Stack gap="var(--sp-3)">
        <header>
          <Cluster gap="var(--sp-2)">
            <Badge size="sm" mono uppercase>{n.kind}</Badge>
            {#if n.entrypoint}
              <Badge size="sm" tone="warn">
                {m.panel_entrypoint_chip({ kind: n.entrypoint.replace("_", " ") })}
              </Badge>
            {/if}
            {#if n.dead}<Badge size="sm" tone="danger">{m.panel_dead()}</Badge>{/if}
            {#if route}<Badge size="sm" mono>{store.index.node(route.from)?.name ?? ""}</Badge>{/if}
          </Cluster>
          <Heading level={2} size="lg" wrap="anywhere">{n.name}</Heading>
          {#if n.file}
            <Text as="div" mono size="xs" tone="muted" wrap="anywhere">{location(n)}</Text>
          {/if}
        </header>

        <Cluster gap="var(--sp-2)">
          {#if hasStory(n)}
            <Button variant="primary" size="sm" title={m.panel_story_title()} onclick={() => onstory(n.id)}>
              {m.panel_story()}
            </Button>
          {/if}
          <Button size="sm" aria-keyshortcuts="i" onclick={() => onimpact(n.id)}>{m.panel_impact()}</Button>
          <Button size="sm" onclick={() => copyQuery(n.id)}>{m.panel_copy_query()}</Button>
          {#if editor}<Button size="sm" as="a" href={editor}>{m.panel_open_in_editor()}</Button>{/if}
        </Cluster>

        {#if f?.doc}<Text as="p" tone="muted" italic>{f.doc}</Text>{/if}

        <div>
          <Section key="effects">
            {#snippet header()}{m.panel_effects()}{/snippet}
            {#if !direct.length && !viaCallees.length}
              <Text variant="caption" tone="muted">{m.panel_pure()}</Text>
            {/if}
            {#if direct.length}
              <ul>
                {#each direct as effect, i (i)}
                  <li>
                    <Badge size="sm" color={EFFECT_COLORS[effect.kind]}>
                      {EFFECT_ICONS[effect.kind]} {effect.kind.replace("_", " ")}
                    </Badge>
                    {#if effect.target}<Text mono>{effect.target}</Text>{/if}
                    <Text variant="caption" tone="muted">{effectDetail(effect)}</Text>
                  </li>
                {/each}
              </ul>
            {/if}
            {#if viaCallees.length}
              <Cluster gap="var(--sp-2)">
                <Text variant="caption" tone="muted">{m.panel_through_callees()}</Text>
                {#each viaCallees as kind (kind)}
                  <Badge size="sm" color={EFFECT_COLORS[kind]}>
                    {EFFECT_ICONS[kind]} {kind.replace("_", " ")}
                  </Badge>
                {/each}
              </Cluster>
            {/if}
          </Section>

          {#if n.file && n.span}
            <Section key="source">
              {#snippet header()}
                {m.panel_source()}
                {#if d.source}
                  <Text mono size="xs" tone="muted">
                    {d.source.file.split("/").pop()}:{d.source.start_line}
                  </Text>
                {/if}
              {/snippet}
              {#if d.source}
                <Source code={model.code} html={model.html} />
              {:else}
                <Text as="p" variant="caption" tone="muted" role="note">{m.panel_source_missing()}</Text>
              {/if}
            </Section>
          {/if}

          {#if f}
            <Section key="signature">
              {#snippet header()}{m.panel_signature_title()}{/snippet}
              <Stack gap="var(--sp-3)">
                <pre class="signature"><code>{f.signature || n.qualified_name}</code></pre>
                {#if f.params.length}
                  <table>
                    <thead>
                      <tr>
                        <th>{m.panel_param_name()}</th>
                        <th>{m.panel_param_type()}</th>
                        <th>{m.panel_param_default()}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {#each f.params as p (p.name)}
                        <tr>
                          <td><code>{p.name}</code></td>
                          <td><code>{p.ty ?? "—"}</code></td>
                          <td><code>{p.default ?? "—"}</code></td>
                        </tr>
                      {/each}
                    </tbody>
                  </table>
                {/if}
                <KeyValue rows={facts(f)} dense />
              </Stack>
            </Section>
          {/if}

          <Section key="runtime">
            {#snippet header()}{m.panel_runtime()}{/snippet}
            {#if model.stats}
              <div class="stats">
                {#each statTiles(model.stats) as tile (tile.label)}
                  <Metric size="sm" surface="sunken" label={tile.label} value={tile.value} />
                {/each}
              </div>
            {:else}
              <Text variant="caption" tone="muted">{m.panel_no_spans()}</Text>
            {/if}
          </Section>

          <Section key="edges">
            {#snippet header()}
              {m.panel_edges_title({
                incoming: d.incoming.filter((e) => e.kind !== "contains").length,
                outgoing: d.outgoing.filter((e) => e.kind !== "contains").length,
              })}
            {/snippet}
            <Stack gap="var(--sp-3)">
              <EdgeList title={m.panel_called_by()} edges={d.incoming} other={(e) => e.from} onpick={pick} />
              <EdgeList title={m.panel_calls()} edges={d.outgoing} other={(e) => e.to} onpick={pick} />
            </Stack>
          </Section>
        </div>
      </Stack>
    {/if}
  </div>
</section>

<style>
  .node-panel {
    position: relative;
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    border: 1px solid var(--c-border);
    border-radius: var(--r-lg);
    background: var(--c-bg-elev);
  }

  .body {
    min-height: 0;
    padding: var(--sp-3) var(--sp-4);
    overflow: auto;
  }

  .close {
    display: none;
  }

  header {
    display: grid;
    gap: var(--sp-1);
    justify-items: start;
  }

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

  .signature {
    margin: 0;
    padding: var(--sp-2) var(--sp-3);
    border-radius: var(--r-md);
    background: var(--surface-fill-2);
    font-size: var(--fs-xs);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-xs);
  }

  th,
  td {
    padding: var(--sp-1) var(--sp-2) var(--sp-1) 0;
    text-align: left;
  }

  th {
    color: var(--c-text-muted);
    font-weight: var(--fw-medium);
  }

  td {
    border-top: 1px solid var(--c-border);
    overflow-wrap: anywhere;
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: var(--sp-2);
  }

  @media (max-width: 1023px) {
    .is-empty {
      display: none;
    }

    .close {
      display: block;
      position: absolute;
      top: var(--sp-1);
      right: var(--sp-1);
      z-index: 1;
    }

    header {
      padding-right: var(--sp-8);
    }
  }
</style>
