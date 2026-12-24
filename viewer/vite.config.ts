import { readFileSync } from "node:fs";
import { paraglideVitePlugin } from "@inlang/paraglide-js";
import adapter from "@sveltejs/adapter-static";
import { sveltekit } from "@sveltejs/kit/vite";
import { defineConfig } from "vitest/config";

const pkg = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8")) as {
  version: string;
};

export default defineConfig(() => {
  const api = process.env.HOSHIZORA_API ?? "http://127.0.0.1:7317";
  return {
    plugins: [
      sveltekit({ adapter: adapter({ pages: "dist" }) }),
      paraglideVitePlugin({
        project: "./project.inlang",
        outdir: "./src/paraglide",
        strategy: ["baseLocale"],
      }),
    ],
    define: {
      __UI_VERSION__: JSON.stringify(pkg.version),
    },
    build: {
      target: "es2022",
      chunkSizeWarningLimit: 1600,
    },
    server: {
      port: 5173,
      proxy: {
        "/api": api,
        "/auth": api,
        "/v1": api,
        "/version": api,
        "/healthz": api,
      },
    },
    test: {
      include: ["tests/**/*.test.ts"],
    },
  };
});
