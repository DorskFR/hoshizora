export function fmtNanos(n: number): string {
  if (n < 1_000) return `${n}ns`;
  if (n < 1_000_000) return `${(n / 1_000).toFixed(1)}µs`;
  if (n < 1_000_000_000) return `${(n / 1_000_000).toFixed(1)}ms`;
  return `${(n / 1_000_000_000).toFixed(2)}s`;
}

export function fmtMs(ms: number): string {
  return ms < 1
    ? `${(ms * 1000).toFixed(0)}µs`
    : ms < 1000
      ? `${ms.toFixed(1)}ms`
      : `${(ms / 1000).toFixed(2)}s`;
}

export function fmtRate(r: number): string {
  return r >= 100
    ? `${r.toFixed(0)}/s`
    : r >= 1
      ? `${r.toFixed(1)}/s`
      : `${(r * 60).toFixed(1)}/min`;
}

export function shortId(id: string): string {
  const hash = id.indexOf("#");
  return hash >= 0 ? id.slice(hash + 1) : id.slice(id.indexOf(":") + 1);
}
