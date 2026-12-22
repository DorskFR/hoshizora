import type { ProjectsApi } from "../api";
import { m } from "../paraglide/messages.js";
import type { Project, ProjectStorage, Storage } from "../types";

const POLL_MS = 1500;

export function busy(p: Project): boolean {
  return p.status === "cloning" || p.status === "indexing";
}

/** The registered projects, what they take on disk, and the actions on them. */
export class HomeModel {
  projects = $state.raw<Project[]>([]);
  storage = $state.raw<Storage | null>(null);
  loaded = $state(false);
  error = $state<string | null>(null);
  url = $state("");
  ref = $state("");
  adding = $state(false);
  /** The project just added, opened as soon as it is ready. */
  openWhenReady = $state<string | null>(null);
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly api: ProjectsApi,
    private readonly onopen: (id: string) => void,
  ) {}

  storageOf(id: string): ProjectStorage | undefined {
    return this.storage?.projects.find((s) => s.id === id);
  }

  get hasClones(): boolean {
    return this.storage?.projects.some((p) => p.clone_bytes !== null) ?? false;
  }

  async refresh(): Promise<void> {
    this.stop();
    try {
      [this.projects, this.storage] = await Promise.all([
        this.api.list().then((p) => p ?? []),
        this.api.storage().catch(() => null),
      ]);
    } catch (err) {
      this.error = m.home_list_failed({ error: (err as Error).message });
    }
    this.loaded = true;
    const added = this.projects.find((p) => p.id === this.openWhenReady);
    if (added && !busy(added)) this.openWhenReady = null;
    if (added?.status === "ready") {
      this.onopen(added.id);
      return;
    }
    if (this.projects.some(busy)) this.timer = setTimeout(() => void this.refresh(), POLL_MS);
  }

  stop(): void {
    clearTimeout(this.timer);
  }

  async add(): Promise<void> {
    const url = this.url.trim();
    if (!url) return;
    this.error = null;
    this.adding = true;
    try {
      const p = await this.api.add({ url, ref: this.ref.trim() || null });
      this.url = "";
      this.ref = "";
      this.openWhenReady = p.id;
      await this.refresh();
    } catch (err) {
      this.error = m.home_add_failed({ url, error: (err as Error).message });
    } finally {
      this.adding = false;
    }
  }

  private async act(call: () => Promise<unknown>): Promise<void> {
    this.error = null;
    try {
      await call();
    } catch (err) {
      this.error = (err as Error).message;
    }
    await this.refresh();
  }

  reindex(id: string): Promise<void> {
    return this.act(() => this.api.reindex(id));
  }

  setAutoRefresh(id: string, on: boolean): Promise<void> {
    return this.act(() => this.api.update(id, { auto_refresh: on }));
  }

  purge(id: string): Promise<void> {
    return this.act(() => this.api.purge(id));
  }

  purgeAll(): Promise<void> {
    return this.act(() => this.api.purgeAll());
  }

  remove(id: string): Promise<void> {
    return this.act(() => this.api.remove(id));
  }
}
