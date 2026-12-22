<script lang="ts">
import Resizer from "../shell/Resizer.svelte";
import type { Store } from "../state";
import type { Insight, TraceSummary } from "../types";
import Insights from "./Insights.svelte";
import type { InsightsModel, TracesModel } from "./lists.svelte";
import NodePanel from "./NodePanel.svelte";
import type { NodeModel } from "./node.svelte";
import Traces from "./Traces.svelte";

let {
  store,
  node,
  insights,
  traces,
  onstory,
  onimpact,
  onflows,
  oninsight,
  ontrace,
}: {
  store: Store;
  node: NodeModel;
  insights: InsightsModel;
  traces: TracesModel;
  onstory: (id: string) => void;
  onimpact: (id: string) => void;
  onflows: () => void;
  oninsight: (i: Insight) => void;
  ontrace: (t: TraceSummary) => void;
} = $props();
</script>

<div class="right">
  <Resizer />
  <NodePanel model={node} {store} {onstory} {onimpact} {onflows} />
  {#if insights.open}<Insights model={insights} {store} onpick={oninsight} />{/if}
  {#if traces.open}<Traces model={traces} onpick={ontrace} />{/if}
</div>

<style>
  .right {
    position: absolute;
    inset: calc(var(--bar-h) + var(--sp-2)) var(--sp-3) var(--sp-3) auto;
    z-index: 7;
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    width: var(--panel-w, 420px);
  }

  @media (max-width: 1023px) {
    .right {
      inset: auto var(--sp-2) var(--sp-2);
      width: auto;
      max-height: 60%;
    }

    :global(body.story-open) .right {
      max-height: 50%;
    }
  }
</style>
