import type { Level } from "../graph/lod";
import type { HeatMetric, Mode, Store } from "../state";
import { SearchModel } from "./search.svelte";

/** What the toolbar shows of the store, whose own fields are not reactive. */
export class ToolbarModel {
  readonly search: SearchModel;
  level = $state<Level>("packages");
  heat = $state<HeatMetric>("off");
  mode = $state<Mode>("explore");
  status = $state("");
  runtimeOn = $state(false);
  /** The live stream is connected. */
  connected = $state(false);
  fps = $state<number | null>(null);

  constructor(private readonly store: Store) {
    this.search = new SearchModel(store);
    this.level = store.level;
    store.on("view", () => {
      this.level = store.level;
    });
    store.on("mode", (mode) => {
      this.mode = mode;
    });
    store.on("status", (text) => {
      this.status = text;
    });
    store.on("runtime", () => {
      this.runtimeOn = store.runtimeOn;
    });
  }

  setLevel(level: Level): void {
    this.store.setLevel(level);
  }

  leaveMode(): void {
    this.store.setMode("explore");
  }
}
