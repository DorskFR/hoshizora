<script lang="ts">
import { Button, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { SplashModel } from "./splash.svelte";

let { model }: { model: SplashModel } = $props();
</script>

{#if model.text !== null}
  <div class="splash" role={model.failed ? "alert" : "status"}>
    <span class="name" lang="ja" aria-hidden="true">星空</span>
    <Text tone={model.failed ? "danger" : "muted"} wrap="anywhere">{model.text}</Text>
    {#if model.hint}<Text variant="caption" tone="muted">{model.hint}</Text>{/if}
    {#if model.home}<Button as="a" href="#/">{m.toolbar_all_projects()}</Button>{/if}
  </div>
{/if}

<style>
  .splash {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-3);
    padding: var(--sp-4);
    text-align: center;
  }

  .name {
    color: var(--c-accent);
    font-size: var(--fs-2xl);
    letter-spacing: 0.3em;
  }
</style>
