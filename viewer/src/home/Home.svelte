<script lang="ts">
import {
  Button,
  Callout,
  Cluster,
  ConfirmModal,
  EmptyState,
  Heading,
  Input,
  Text,
  ThemePicker,
  Toaster,
} from "@dorsk/tsumikit";
import { onMount } from "svelte";
import AccountMenu from "../account/AccountMenu.svelte";
import { serverInfo, versionsLabel } from "../chrome";
import { m } from "../paraglide/messages.js";
import { usageText } from "./format";
import type { HomeModel } from "./home.svelte";
import ProjectCard from "./ProjectCard.svelte";

let { model, onopen }: { model: HomeModel; onopen: (id: string) => void } = $props();

interface Question {
  title: string;
  message: string;
  confirm: string;
  act: () => Promise<void>;
}
let question = $state.raw<Question | null>(null);

onMount(() => {
  void model.refresh();
  return () => model.stop();
});
</script>

<main class="home">
  <header class="home-head">
    <img class="logo" src="./favicon.svg" alt="" width="40" height="40" />
    <div class="title">
      <Heading level={1} size="xl">hoshizora</Heading>
      <span class="versions">
        <Text mono size="xs" tone="muted">
          {#await serverInfo()}{versionsLabel(null)}{:then info}{versionsLabel(info.version)}{/await}
        </Text>
      </span>
      <Text as="p" tone="muted">{m.home_subtitle()}</Text>
    </div>
    <span class="theme-picker">
      <AccountMenu />
      <ThemePicker box="md" placement="bottom-end" />
    </span>
  </header>

  <section>
    <Heading level={2} size="sm">{m.home_add_title()}</Heading>
    <form
      class="add-form"
      onsubmit={(ev) => {
        ev.preventDefault();
        void model.add();
      }}
    >
      <div class="url">
        <Input
          type="text"
          autofocus
          autocomplete="off"
          spellcheck={false}
          bind:value={model.url}
          placeholder="https://github.com/owner/repo"
          aria-label={m.home_url_label()}
        />
      </div>
      <div class="ref">
        <Input
          type="text"
          autocomplete="off"
          spellcheck={false}
          bind:value={model.ref}
          placeholder={m.home_ref_placeholder()}
          aria-label={m.home_ref_label()}
        />
      </div>
      <Button variant="primary" type="submit" shrink={false} loading={model.adding}>
        {m.home_add_button()}
      </Button>
    </form>
    {#if model.error}<Callout tone="danger">{model.error}</Callout>{/if}
  </section>

  <section>
    <Cluster gap="var(--sp-2) var(--sp-3)">
      <Heading level={2} size="sm" grow>{m.home_projects_title()}</Heading>
      {#if model.storage}
        <Text size="xs" tone="muted">{usageText(model.storage)}</Text>
        <Button
          size="sm"
          disabled={!model.hasClones}
          title={m.home_purge_all_title()}
          onclick={() => {
            question = {
              title: m.home_purge_all(),
              message: m.home_purge_all_confirm(),
              confirm: m.home_purge_all(),
              act: () => model.purgeAll(),
            };
          }}
        >
          {m.home_purge_all()}
        </Button>
      {/if}
    </Cluster>
    {#each model.projects as p (p.id)}
      <ProjectCard
        project={p}
        usage={model.storageOf(p.id)}
        opensWhenReady={model.openWhenReady === p.id}
        onopen={() => onopen(p.id)}
        onreindex={() => model.reindex(p.id)}
        onautorefresh={(on) => model.setAutoRefresh(p.id, on)}
        onpurge={() => {
          question = {
            title: m.home_purge(),
            message: m.home_purge_confirm({ name: p.name }),
            confirm: m.home_purge(),
            act: () => model.purge(p.id),
          };
        }}
        onremove={() => {
          question = {
            title: m.home_delete(),
            message: m.home_remove_confirm({ name: p.name }),
            confirm: m.home_delete(),
            act: () => model.remove(p.id),
          };
        }}
      />
    {:else}
      {#if model.loaded}<EmptyState size="compact" title={m.home_empty()} />{/if}
    {/each}
  </section>
</main>
<Toaster />

{#if question}
  {@const q = question}
  <ConfirmModal
    open
    tone="danger"
    title={q.title}
    message={q.message}
    confirmLabel={q.confirm}
    onconfirm={async () => {
      await q.act();
      question = null;
    }}
    oncancel={() => {
      question = null;
    }}
  />
{/if}

<style>
  .home {
    display: grid;
    gap: var(--sp-8);
    align-content: start;
    width: 100%;
    max-width: 60rem;
    height: 100%;
    margin: 0 auto;
    padding: var(--sp-10) var(--sp-4);
    overflow: auto;
  }

  .home-head {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
  }

  .title {
    flex: 1 1 0;
    min-width: 0;
  }

  .theme-picker {
    display: inline-flex;
  }

  section {
    display: grid;
    gap: var(--sp-3);
    min-width: 0;
  }

  .add-form {
    display: flex;
    gap: var(--sp-2);
  }

  .url {
    flex: 3 1 0;
    min-width: 0;
  }

  .ref {
    flex: 1 1 0;
    min-width: 0;
  }

  @media (max-width: 767px) {
    .home {
      padding: var(--sp-6) var(--sp-4);
    }

    .add-form {
      flex-wrap: wrap;
    }

    .url {
      flex-basis: 100%;
    }
  }
</style>
