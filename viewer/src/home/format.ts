import { m } from "../paraglide/messages.js";
import type { Project, ProjectStorage, Storage } from "../types";

export function sourceText(p: Project): string {
  if (p.source.kind === "path") return p.source.path;
  return p.source.ref ? `${p.source.url} @ ${p.source.ref}` : p.source.url;
}

export function ago(iso: string, now = Date.now()): string {
  const s = (now - Date.parse(iso)) / 1000;
  if (Number.isNaN(s)) return iso;
  if (s < 60) return m.home_ago_just_now();
  if (s < 3600) return m.home_ago_minutes({ count: Math.round(s / 60) });
  if (s < 86400) return m.home_ago_hours({ count: Math.round(s / 3600) });
  return m.home_ago_days({ count: Math.round(s / 86400) });
}

export function bytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[i]}`;
}

export function compact(n: number): string {
  if (n >= 10_000) return `${Math.round(n / 1000)}k`;
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

export function usageText(s: Storage): string {
  const parts = [
    m.home_usage_clones({ size: bytes(s.clone_bytes) }),
    m.home_usage_graphs({ size: bytes(s.graph_bytes) }),
  ];
  if (s.disk)
    parts.push(
      m.home_usage_disk({ free: bytes(s.disk.free_bytes), total: bytes(s.disk.total_bytes) }),
    );
  return parts.join(" · ");
}

export function projectUsage(p: Project, s: ProjectStorage): string {
  const graph = bytes(s.graph_bytes);
  if (p.source.kind !== "git") return m.home_usage_graph({ graph });
  return m.home_usage_project({
    clone: s.clone_bytes === null ? m.home_usage_purged() : bytes(s.clone_bytes),
    graph,
  });
}
