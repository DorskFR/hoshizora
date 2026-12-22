<script lang="ts">
import { Button, Callout, Heading, IconButton, Text } from "@dorsk/tsumikit";
import { m } from "../paraglide/messages.js";
import type { Story } from "../types";
import Diagram from "./Diagram.svelte";
import type { StoryModel } from "./story.svelte";

let {
  model,
  onpick,
  onmap,
  onclose,
}: {
  model: StoryModel;
  onpick: (id: string) => void;
  onmap: (story: Story) => void;
  onclose: () => void;
} = $props();
</script>

<section class="story" hidden={!model.open} aria-label={m.story_aria()}>
  <header class="story-head">
    <div class="title">
      <Text variant="eyebrow" tone="warn">{m.story_eyebrow()}</Text>
      <span class="story-name"><Heading level={2} size="lg" truncate>{model.title}</Heading></span>
      <Text variant="caption" tone="muted" aria-live="polite">{model.summary}</Text>
    </div>
    <div class="key">
      <Text variant="caption" tone="muted"><i></i> {m.story_key_awaited()}</Text>
      <Text variant="caption" tone="muted"><i class="dashed"></i> {m.story_key_fire_and_forget()}</Text>
      <Text variant="caption" tone="muted"><i class="faint"></i> {m.story_key_guessed()}</Text>
    </div>
    <div class="controls">
      <IconButton icon="minus" label={m.story_zoom_out()} variant="ghost" onclick={() => model.zoomBy(0.8)} />
      <IconButton icon="plus" label={m.story_zoom_in()} variant="ghost" onclick={() => model.zoomBy(1.25)} />
      <Button size="sm" title={m.story_fit_to_screen()} onclick={() => model.fit("all")}>
        {m.story_fit()}
      </Button>
      <Button
        size="sm"
        title={m.story_show_on_map_title()}
        disabled={!model.story}
        onclick={() => model.story && onmap(model.story)}
      >
        {m.story_show_on_map()}
      </Button>
      <IconButton icon="x" label={m.story_close_aria()} variant="ghost" onclick={onclose} />
    </div>
  </header>
  {#if model.note}
    <div class="note">
      <Callout tone={model.failed ? "danger" : "warn"}>{model.note}</Callout>
    </div>
  {/if}
  <Diagram {model} {onpick} />
</section>

<style>
  .story {
    position: absolute;
    inset: var(--bar-h) calc(var(--panel-w, 420px) + var(--sp-5)) 0 0;
    z-index: 6;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--c-border);
    background: var(--c-bg);
    container-type: inline-size;
  }

  .story[hidden] {
    display: none;
  }

  .story-head {
    display: flex;
    align-items: center;
    gap: var(--sp-4);
    padding: var(--sp-2) var(--sp-4);
    border-bottom: 1px solid var(--c-border);
    background: var(--c-bg-elev);
  }

  .title {
    display: grid;
    flex: 1 1 0;
    min-width: 0;
  }

  .story-name {
    min-width: 0;
  }

  .key {
    display: flex;
    gap: var(--sp-3);
    white-space: nowrap;
  }

  i {
    display: inline-block;
    width: var(--sp-5);
    border-top: 2px solid var(--c-text-muted);
    vertical-align: middle;
  }

  .dashed {
    border-top-style: dashed;
  }

  .faint {
    opacity: 0.4;
  }

  .controls {
    display: flex;
    flex: none;
    align-items: center;
    gap: var(--sp-1);
  }

  .note {
    padding: var(--sp-2) var(--sp-4);
  }

  @container (max-width: 48rem) {
    .key {
      display: none;
    }
  }

  @media (max-width: 1023px) {
    .story {
      right: 0;
      border-right: none;
    }
  }

  @media (max-width: 767px) {
    .story-head {
      flex-wrap: wrap;
      gap: var(--sp-2);
      padding: var(--sp-2) var(--sp-3);
    }

    .title {
      flex-basis: 100%;
    }
  }
</style>
