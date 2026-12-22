<script lang="ts">
import { Callout, EmptyState, Heading, IconButton } from "@dorsk/tsumikit";
import type { Snippet } from "svelte";
import { m } from "../paraglide/messages.js";

let {
  title,
  closeLabel,
  loading,
  error,
  onclose,
  actions,
  children,
}: {
  title: string;
  closeLabel: string;
  loading: boolean;
  error: string | null;
  onclose: () => void;
  actions?: Snippet;
  children: Snippet;
} = $props();
</script>

<section class="side-list" aria-label={title}>
  <header>
    <Heading level={2} size="sm" grow>{title}</Heading>
    {@render actions?.()}
    <IconButton icon="x" label={closeLabel} variant="ghost" box="sm" onclick={onclose} />
  </header>
  <div class="body">
    {#if error}
      <Callout tone="danger">{error}</Callout>
    {:else if loading}
      <EmptyState loading title={m.lists_loading()} size="compact" />
    {:else}
      {@render children()}
    {/if}
  </div>
</section>

<style>
  .side-list {
    flex: 0 1 45%;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    border: 1px solid var(--c-border);
    border-radius: var(--r-lg);
    background: var(--c-bg-elev);
  }

  header {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    padding: var(--sp-2) var(--sp-2) var(--sp-2) var(--sp-4);
    border-bottom: 1px solid var(--c-border);
  }

  .body {
    display: grid;
    gap: var(--sp-2);
    align-content: start;
    min-height: 0;
    padding: var(--sp-3) var(--sp-4);
    overflow: auto;
  }
</style>
