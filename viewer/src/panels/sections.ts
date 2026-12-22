const KEY = "hoshizora.sections";
const DEFAULT_OPEN: Record<string, boolean> = {
  effects: true,
  source: true,
  signature: false,
  runtime: false,
  edges: false,
};

function saved(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, boolean>;
  } catch {
    return {};
  }
}

/** Open state of a node panel section, remembered across nodes and reloads. */
export function sectionOpen(key: string): boolean {
  return saved()[key] ?? DEFAULT_OPEN[key] ?? true;
}

export function rememberSection(key: string, open: boolean): void {
  localStorage.setItem(KEY, JSON.stringify({ ...saved(), [key]: open }));
}
