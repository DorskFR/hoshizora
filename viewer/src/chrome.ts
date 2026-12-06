import "@dorsk/tsumikit/styles/variables.css";
import "@dorsk/hmm/scoped.css";
import { init as initFeedback } from "@dorsk/hmm";
import { ThemePicker } from "@dorsk/tsumikit";
import { mount } from "svelte";
import { isMockMode } from "./api";
import { m } from "./paraglide/messages.js";
import { h } from "./ui/dom";

export const UI_VERSION = __UI_VERSION__;
export const PROJECT_KEY = "hoshizora";

export interface ServerInfo {
  version: string | null;
  feedbackEndpoint: string | null;
}

async function json<T>(url: string): Promise<T | null> {
  try {
    const res = await fetch(url, { headers: { accept: "application/json" } });
    if (!res.ok || !(res.headers.get("content-type") ?? "").includes("json")) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

let info: Promise<ServerInfo> | null = null;

export function serverInfo(): Promise<ServerInfo> {
  info ??= isMockMode()
    ? Promise.resolve({ version: null, feedbackEndpoint: null })
    : Promise.all([
        json<{ version: string }>("./version"),
        json<{ feedback_endpoint: string | null }>("./api/config"),
      ]).then(([v, c]) => ({
        version: v?.version ?? null,
        feedbackEndpoint: c?.feedback_endpoint?.trim() || null,
      }));
  return info;
}

export function versionsLabel(server: string | null): string {
  return server === null
    ? m.chrome_versions_ui_only({ ui: UI_VERSION })
    : m.chrome_versions({ server, ui: UI_VERSION });
}

export function versionsEl(): HTMLElement {
  const el = h("span", { class: "versions" }, versionsLabel(null));
  void serverInfo().then((s) => {
    el.textContent = versionsLabel(s.version);
  });
  return el;
}

export function logo(size: number): HTMLImageElement {
  return h("img", { class: "logo", src: "./favicon.svg", alt: "", width: size, height: size });
}

export function brand(tag: "button" | "div", onclick: (() => void) | null): HTMLElement {
  return h(
    tag,
    {
      class: "brand",
      title: onclick ? m.toolbar_all_projects() : "",
      onclick: () => onclick?.(),
    },
    logo(22),
    h(
      "span",
      { class: "brand-text" },
      h("span", { class: "brand-name" }, "hoshizora"),
      versionsEl(),
    ),
  );
}

export function themePicker(): HTMLElement {
  const target = h("span", { class: "theme-picker" });
  mount(ThemePicker, { target, props: { box: "sm", placement: "bottom-end" } });
  return target;
}

export function startFeedback(route: () => string): void {
  void serverInfo().then((s) => {
    if (!s.feedbackEndpoint) return;
    initFeedback({
      projectKey: PROJECT_KEY,
      endpoint: s.feedbackEndpoint,
      context: () => ({
        appVersion: UI_VERSION,
        serverVersion: s.version ?? "unknown",
        route: route(),
      }),
    });
  });
}
