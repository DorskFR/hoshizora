const KEY = "hoshizora.panelWidth";
const MIN = 300;
const WIDE = 0.6;
export const NARROW = 420;

export function clampPanelWidth(px: number, viewport: number): number {
  return Math.round(Math.min(Math.max(px, MIN), Math.max(MIN, viewport * 0.8)));
}

export function storedWidth(): number {
  const v = Number(localStorage.getItem(KEY));
  return Number.isFinite(v) && v > 0 ? v : NARROW;
}

export function storeWidth(px: number): void {
  localStorage.setItem(KEY, String(px));
}

/** Double-click goes between narrow and wide enough to read code. */
export function toggledWidth(current: number, viewport: number): number {
  const wide = Math.round(viewport * WIDE);
  return current >= wide - 10 ? NARROW : wide;
}
