import type { RuntimeSpan } from "../types";

const KEPT = 10;

/** The last spans of the live stream, newest first. */
export class TickerModel {
  on = $state(false);
  spans = $state.raw<RuntimeSpan[]>([]);

  add(span: RuntimeSpan): void {
    this.spans = [span, ...this.spans].slice(0, KEPT);
  }
}
