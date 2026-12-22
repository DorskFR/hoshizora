<script lang="ts">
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

<NodePanel model={node} {store} {onstory} {onimpact} {onflows} />
{#if insights.open}<Insights model={insights} {store} onpick={oninsight} />{/if}
{#if traces.open}<Traces model={traces} onpick={ontrace} />{/if}
