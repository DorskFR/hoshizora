<script lang="ts">
import { Disclosure } from "@dorsk/tsumikit";
import type { Snippet } from "svelte";
import { rememberSection, sectionOpen } from "./sections";

let { key, header, children }: { key: string; header: Snippet; children: Snippet } = $props();
</script>

<div class="section">
  <Disclosure
    {header}
    open={sectionOpen(key)}
    onchange={(open) => rememberSection(key, open)}
    chevron="start"
    size="compact"
    flush
  >
    <div class="content">{@render children()}</div>
  </Disclosure>
</div>

<style>
  .section {
    padding: var(--sp-3) 0;
    border-top: 1px solid var(--c-border);
  }

  .content {
    padding-top: var(--sp-2);
  }
</style>
