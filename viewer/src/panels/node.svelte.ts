import type { Store } from "../state";
import type { GraphNode, NodeDetail, NodeStats } from "../types";
import { highlight, shikiLang } from "./highlight";
import { dedent } from "./node-view";

const CHILDREN_SHOWN = 200;

export interface Container {
  node: GraphNode;
  expanded: boolean;
  count: number;
  children: GraphNode[];
}

/** What the node panel shows for the current selection. */
export class NodeModel {
  detail = $state.raw<NodeDetail | null>(null);
  container = $state.raw<Container | null>(null);
  stats = $state.raw<NodeStats | null>(null);
  code = $state("");
  /** The highlighted source, once the highlighter is loaded. */
  html = $state<string | null>(null);
  loading = $state(false);
  error = $state<string | null>(null);
  readonly empty = $derived(!this.detail && !this.container && !this.loading && !this.error);
  private token = 0;

  constructor(private readonly store: Store) {
    store.on("selection", (id) => void this.load(id));
    store.on("stats", () => {
      if (this.detail) this.stats = this.store.stats.get(this.detail.node.id) ?? null;
    });
    store.on("view", () => {
      if (this.container) this.container = this.containerOf(this.container.node);
    });
  }

  private containerOf(node: GraphNode): Container {
    const ids = this.store.index.children.get(node.id) ?? [];
    return {
      node,
      expanded: this.store.expanded.has(node.id),
      count: ids.length,
      children: ids
        .slice(0, CHILDREN_SHOWN)
        .map((id) => this.store.index.node(id))
        .filter((n): n is GraphNode => !!n),
    };
  }

  private async load(id: string | null): Promise<void> {
    const token = ++this.token;
    const node = id ? this.store.index.node(id) : undefined;
    this.detail = null;
    this.container = null;
    this.error = null;
    this.html = null;
    this.loading = false;
    if (!id) return;
    if (node?.kind === "package" || node?.kind === "file") {
      this.container = this.containerOf(node);
      return;
    }
    this.loading = true;
    try {
      const detail = await this.store.backend.node(id);
      if (token !== this.token) return;
      this.stats = detail.stats ?? null;
      if (detail.stats) this.store.stats.set(id, detail.stats);
      else this.store.stats.delete(id);
      this.code = dedent(detail.source?.text ?? "");
      this.detail = detail;
      void this.highlight(detail, token);
    } catch (err) {
      if (token === this.token) this.error = (err as Error).message;
    } finally {
      if (token === this.token) this.loading = false;
    }
  }

  private async highlight(d: NodeDetail, token: number): Promise<void> {
    if (!d.source) return;
    try {
      const lang = shikiLang(d.node.language, d.node.file);
      const html = await highlight(this.code, lang, d.source.start_line);
      if (token === this.token) this.html = html;
    } catch {
      /* the plain text stays */
    }
  }
}
