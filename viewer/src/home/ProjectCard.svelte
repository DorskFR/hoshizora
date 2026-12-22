<script lang="ts">
import { Badge, Button, Checkbox, Cluster, Heading, Spinner, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { Project, ProjectStorage } from "../types";
import { ago, compact, projectUsage, sourceText } from "./format";
import { busy } from "./home.svelte";

let {
  project: p,
  usage,
  opensWhenReady,
  onopen,
  onreindex,
  onautorefresh,
  onpurge,
  onremove,
}: {
  project: Project;
  usage: ProjectStorage | undefined;
  opensWhenReady: boolean;
  onopen: () => void;
  onreindex: () => void;
  onautorefresh: (on: boolean) => void;
  onpurge: () => void;
  onremove: () => void;
} = $props();

const STATUS = {
  cloning: { text: m.home_status_cloning, tone: "info" },
  indexing: { text: m.home_status_indexing, tone: "info" },
  ready: { text: m.home_status_ready, tone: "success" },
  failed: { text: m.home_status_failed, tone: "danger" },
} as const;

const working = $derived(busy(p));
const git = $derived(p.source.kind === "git");
const cloned = $derived(usage?.clone_bytes != null);
const facts = $derived(
  [
    p.commit?.slice(0, 8),
    p.indexed_at && m.home_indexed({ ago: ago(p.indexed_at) }),
    p.status === "ready" && m.home_counts({ nodes: compact(p.nodes), edges: compact(p.edges) }),
    usage && projectUsage(p, usage),
  ].filter(Boolean),
);
</script>

<article class="project-card" aria-label={p.name}>
  <div class="main">
    <Cluster gap="var(--sp-2)">
      <Heading level={3} size="md">{p.name}</Heading>
      <Badge size="sm" tone={STATUS[p.status].tone}>
        {#if working}<Spinner decorative />{/if}
        {STATUS[p.status].text()}
      </Badge>
      {#if opensWhenReady && working}
        <Text variant="caption" tone="muted">{m.home_opens_when_ready()}</Text>
      {/if}
    </Cluster>
    <Text as="div" mono size="xs" tone="muted" wrap="anywhere">{sourceText(p)}</Text>
    <Text as="div" size="xs" tone="muted">{facts.join(" · ")}</Text>
    {#if git && usage && !cloned && !working}
      <Text as="div" size="xs" tone="muted">{m.home_clone_purged()}</Text>
    {/if}
    {#if p.error}<Text as="div" size="xs" tone="danger" wrap="anywhere">{p.error}</Text>{/if}
  </div>
  <Cluster gap="var(--sp-2)">
    <Button variant="primary" size="sm" disabled={p.status !== "ready"} onclick={onopen}>
      {m.home_open()}
    </Button>
    <Button size="sm" disabled={working} title={m.home_reindex_title()} onclick={onreindex}>
      {m.home_reindex()}
    </Button>
    {#if git}
      <Checkbox
        size="sm"
        checked={p.auto_refresh ?? false}
        label={m.home_auto_refresh()}
        title={m.home_auto_refresh_title()}
        onchange={(ev: Event & { currentTarget: HTMLInputElement }) =>
          onautorefresh(ev.currentTarget.checked)}
      />
      <Button size="sm" disabled={working || !cloned} title={m.home_purge_title()} onclick={onpurge}>
        {m.home_purge()}
      </Button>
    {/if}
    <Button size="sm" hoverDanger disabled={working} onclick={onremove}>{m.home_delete()}</Button>
  </Cluster>
</article>

<style>
  .project-card {
    display: flex;
    align-items: center;
    gap: var(--sp-3) var(--sp-4);
    padding: var(--sp-4);
    border: 1px solid var(--c-border);
    border-radius: var(--r-lg);
    background: var(--c-bg-elev);
  }

  .main {
    display: grid;
    flex: 1 1 0;
    gap: var(--sp-1);
    min-width: 0;
  }

  @media (max-width: 767px) {
    .project-card {
      display: grid;
    }
  }
</style>
