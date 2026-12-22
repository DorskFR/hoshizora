import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "e2e",
  expect: { timeout: 15_000 },
  use: { baseURL: "http://localhost:4319/" },
  webServer: {
    command: "npx vite build && npx vite preview --port 4319 --strictPort",
    url: "http://localhost:4319/",
    reuseExistingServer: false,
    timeout: 180_000,
  },
});
