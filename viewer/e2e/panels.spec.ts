import { expect, test } from "@playwright/test";
import type { Store } from "../src/state";

const SUBMIT = encodeURIComponent(
  "fn:webui/src/lib/components/organisms/spawn/SpawnForm.svelte#SpawnForm.submit",
);

test.use({ viewport: { width: 1440, height: 900 } });

test("the insights and traces lists open, refresh and close", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto("?mock#/p/shop");
  for (const [button, title] of [
    ["Insights", "Insights"],
    ["Traces", "Recent traces"],
  ] as const) {
    await page.locator(".toolbar").getByRole("button", { name: button, exact: true }).click();
    const list = page.getByRole("region", { name: title });
    await expect(list.locator(".body").getByRole("button").first()).toBeVisible();
  }
  const traces = page.getByRole("region", { name: "Recent traces" });
  await traces.getByRole("button", { name: "Refresh traces" }).click();
  await traces.getByRole("button", { name: "Close traces" }).click();
  await expect(traces).toBeHidden();
  expect(errors).toEqual([]);
});

test("a section stays as it was left on the next node", async ({ page }) => {
  await page.goto(`?mock#/p/dorskfr-cctui/node/${SUBMIT}`);
  const panel = page.getByRole("region", { name: "Node details" });
  await expect(panel.getByRole("heading", { name: "submit" })).toBeVisible();
  const edges = panel.getByRole("button", { name: /^Callers/ });
  await expect(edges).toHaveAttribute("aria-expanded", "false");
  await edges.click();
  await panel.getByRole("button", { name: "validateSpawn" }).click();
  await expect(panel.getByRole("heading", { name: "validateSpawn" })).toBeVisible();
  await expect(panel.getByRole("button", { name: /^Callers/ })).toHaveAttribute(
    "aria-expanded",
    "true",
  );
});

test("a function with two parameters of the same name is shown", async ({ page }) => {
  await page.goto("?mock#/p/dorskfr-cctui");
  await page.waitForFunction(() => "hoshizora" in window);
  await page.evaluate((id) => {
    const { store } = (window as unknown as { hoshizora: { store: Store } }).hoshizora;
    const f = store.index.node(id)?.function;
    if (!f) throw new Error("no such function");
    f.params = ["cli", "_", "_"].map((name) => ({ name, ty: null, default: null }));
    store.select(id);
  }, decodeURIComponent(SUBMIT));
  const panel = page.getByRole("region", { name: "Node details" });
  await panel.getByRole("button", { name: /^Signature/ }).click();
  await expect(panel.locator("table tbody tr")).toHaveCount(3);
});
