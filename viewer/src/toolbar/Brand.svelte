<script lang="ts">
import { Button, Text } from "@dorsk/tsumikit";
import { serverInfo, versionsLabel } from "../chrome";
import { m } from "../paraglide/messages.js";

let { onhome }: { onhome: (() => void) | null } = $props();
</script>

{#snippet content()}
  <img class="logo" src="./favicon.svg" alt="" width="22" height="22" />
  <span class="text">
    <span class="name">hoshizora</span>
    <span class="versions">
      <Text mono size="xs" tone="muted">
        {#await serverInfo()}{versionsLabel(null)}{:then info}{versionsLabel(info.version)}{/await}
      </Text>
    </span>
  </span>
{/snippet}

{#if onhome}
  <Button variant="link"  title={m.toolbar_all_projects()} onclick={onhome}>
    <span class="brand">{@render content()}</span>
  </Button>
{:else}
  <span class="brand">{@render content()}</span>
{/if}

<style>
  .brand {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .text {
    display: grid;
    justify-items: start;
    line-height: 1.2;
  }

  .name {
    color: var(--c-text);
    font-weight: var(--fw-bold);
  }

  @media (pointer: coarse) {
    .brand {
      min-height: var(--touch-target);
    }
  }

  @media (max-width: 767px) {
    .name {
      display: none;
    }
  }
</style>
