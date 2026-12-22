import { expect, test } from "@playwright/test";

test.describe("desktop", () => {
  test.use({ viewport: { width: 1280, height: 800 } });

  test("the toolbar fits a small desktop", async ({ page }) => {
    await page.goto("?mock#/p/shop");
    await expect(page.locator(".toolbar .theme-picker")).toBeVisible();
    const out = await page
      .locator(".toolbar *")
      .evaluateAll((els) => els.filter((e) => e.getBoundingClientRect().right > innerWidth).length);
    expect(out).toBe(0);
  });

  test("search finds a function by keyboard and opens its story", async ({ page }) => {
    await page.goto("?mock#/p/shop");
    await expect(page.locator(".toolbar")).toBeVisible();
    await page.keyboard.press("/");
    await page.keyboard.type("insert_order");
    const hits = page.locator("#search-results");
    await expect(hits.getByRole("button", { name: /insert_order/ }).first()).toBeVisible();
    await page.keyboard.press("Shift+Enter");
    await expect(page.locator(".story-name")).toHaveText("insert_order");
    await expect(hits).toBeHidden();
  });

  test("the flows dialog filters, opens a story on Enter and closes on Escape", async ({
    page,
  }) => {
    await page.goto("?mock#/p/shop");
    await expect(page.locator(".toolbar")).toBeVisible();
    await page.keyboard.press("e");
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("searchbox")).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await page.keyboard.press("e");
    await page.keyboard.type("nightly");
    await expect(dialog.getByRole("region")).toHaveCount(4);
    await expect(dialog.getByRole("listitem")).toHaveCount(1);
    await page.keyboard.press("Enter");
    await expect(page.locator(".story-name")).toHaveText("nightly_reconcile");
  });

  test("a story hides the map, its legend and the drawer until it is closed", async ({ page }) => {
    await page.goto("?mock#/p/shop");
    const legend = page.locator(".legend");
    const covered = [legend, page.locator(".canvas"), page.locator(".drawer")];
    await expect(legend).toBeVisible();
    await page.locator(".toolbar").getByRole("button", { name: "Traces" }).click();
    await page
      .getByRole("button", { name: /onSubmit/ })
      .first()
      .click();
    await expect(page.locator(".drawer")).toBeVisible();
    await page.keyboard.press("e");
    await page.keyboard.type("nightly");
    await page.keyboard.press("Enter");
    await expect(page.locator(".story")).toBeVisible();
    for (const el of covered) await expect(el).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(page.locator(".story")).toBeHidden();
    await expect(page.locator(".canvas")).toBeVisible();
  });

  test("a project is deleted only after the question is answered", async ({ page }) => {
    await page.goto("?mock#/");
    const card = page.getByRole("article", { name: "shop" });
    await card.getByRole("button", { name: "Delete" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    await expect(card).toBeVisible();
    await card.getByRole("button", { name: "Delete" }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
    await expect(card).toBeHidden();
    await expect(page.getByRole("dialog")).toBeHidden();
  });

  test("hiding an effect in the legend leaves the others on", async ({ page }) => {
    await page.goto("?mock#/p/shop");
    const legend = page.getByRole("complementary", { name: "Map options and legend" });
    await legend.getByRole("button", { name: /Map options/ }).click();
    const network = legend.getByRole("button", { name: "network" });
    await expect(network).toHaveAttribute("aria-pressed", "true");
    await network.click();
    await expect(network).toHaveAttribute("aria-pressed", "false");
    await expect(legend.getByRole("button", { pressed: true })).toHaveCount(13);
  });
});

test("on a phone a picked trace is not hidden behind the list", async ({ browser }) => {
  const page = await browser.newPage({ viewport: { width: 390, height: 800 } });
  await page.goto("?mock#/p/shop");
  await page.locator(".toolbar").getByRole("button", { name: "Traces" }).click();
  const list = page.getByRole("region", { name: "Recent traces" });
  await list
    .getByRole("button", { name: /onSubmit/ })
    .first()
    .click();
  await expect(list).toBeHidden();
  await expect(page.getByRole("img", { name: /waterfall/i })).toBeVisible();
  await page.close();
});
