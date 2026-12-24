import "@dorsk/tsumikit/styles/variables.css";
import "@dorsk/hmm/scoped.css";
import { init as initFeedback } from "@dorsk/hmm";
import { isMockMode } from "./api";
import { m } from "./paraglide/messages.js";
import type { UiConfig } from "./types";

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
    : Promise.all([json<{ version: string }>("./version"), json<UiConfig>("./api/config")]).then(
        ([v, c]) => ({
          version: v?.version ?? null,
          feedbackEndpoint: c?.feedback_endpoint?.trim() || null,
        }),
      );
  return info;
}

export function versionsLabel(server: string | null): string {
  return server === null
    ? m.chrome_versions_ui_only({ ui: UI_VERSION })
    : m.chrome_versions({ server, ui: UI_VERSION });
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
