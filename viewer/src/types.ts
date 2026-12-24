import type { EffectKind, NodeKind } from "./wire";

export type * from "./wire";
export type { Node as GraphNode, Trace as TraceSummary } from "./wire";

export const SYNTHETIC_KINDS: ReadonlySet<NodeKind> = new Set<NodeKind>([
  "route",
  "table",
  "host",
  "topic",
  "dependency",
]);

export const EFFECT_KINDS: readonly EffectKind[] = [
  "network",
  "db_read",
  "db_write",
  "db_delete",
  "fs_read",
  "fs_write",
  "process",
  "spawn",
  "join",
  "lock",
  "publish",
  "subscribe",
  "sleep",
  "blocking",
];
