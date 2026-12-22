import { expect, type Page, test } from "@playwright/test";

const SUBMIT = encodeURIComponent(
  "fn:webui/src/lib/components/organisms/spawn/SpawnForm.svelte#SpawnForm.submit",
);

test.use({ viewport: { width: 1440, height: 900 } });

async function openStory(page: Page) {
  await page.goto(`?mock#/p/dorskfr-cctui/story/${SUBMIT}`);
  await expect(page.locator(".story-name")).toHaveText("SpawnForm.submit");
}

const step = (page: Page, name: string) =>
  page.locator(".story").getByRole("button", { name: new RegExp(`${name}$`) });

test("a step opens in the side panel by click and by keyboard", async ({ page }) => {
  await openStory(page);
  const panel = page.getByRole("region", { name: "Node details" });
  await step(page, "spawn_session").first().click();
  await expect(panel.getByRole("heading", { name: "spawn_session" })).toBeVisible();
  await step(page, "dispatch_spawn").first().focus();
  await page.keyboard.press("Enter");
  await expect(panel.getByRole("heading", { name: "dispatch_spawn" })).toBeVisible();
});

test("dragging the diagram moves it and does not open the step under the pointer", async ({
  page,
}) => {
  await openStory(page);
  const target = step(page, "spawn_session").first();
  const before = (await target.boundingBox())!;
  await page.mouse.move(before.x + 20, before.y + 20);
  await page.mouse.down();
  await page.mouse.move(before.x + 70, before.y + 50, { steps: 4 });
  await page.mouse.up();
  const after = (await target.boundingBox())!;
  expect(Math.round(after.x - before.x)).toBe(50);
  expect(Math.round(after.y - before.y)).toBe(30);
  await expect(page.getByRole("heading", { name: "submit", exact: true })).toBeVisible();
});

test("helpers unfold in their step and the diagram zooms", async ({ page }) => {
  await openStory(page);
  const toggle = page
    .locator(".story")
    .getByRole("button", { name: /2 helpers/ })
    .first();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  const first = step(page, "SpawnForm.submit").first();
  const before = (await first.boundingBox())!.width;
  await page.locator(".story").getByRole("button", { name: "Zoom in" }).click();
  expect((await first.boundingBox())!.width / before).toBeCloseTo(1.25, 1);
});

test("the story and the map take a light theme", async ({ page }) => {
  await openStory(page);
  await page.locator(".toolbar .theme-picker button[aria-haspopup]").click();
  await page.getByRole("button", { name: "Light", exact: true }).click();
  const lightness = await page.locator(".story").evaluate((el) => {
    const c = new OffscreenCanvas(1, 1).getContext("2d")!;
    c.fillStyle = getComputedStyle(el).backgroundColor;
    c.fillRect(0, 0, 1, 1);
    return Math.min(...c.getImageData(0, 0, 1, 1).data.slice(0, 3));
  });
  expect(lightness).toBeGreaterThan(200);
});

test("the side panel is resized by keyboard and keeps its width", async ({ page }) => {
  await page.goto("?mock#/p/shop");
  const panel = page.locator(".node-panel");
  await expect(panel).toBeVisible();
  const before = (await panel.boundingBox())!.width;
  await page.getByRole("separator", { name: /resize/i }).focus();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(async () => (await panel.boundingBox())!.width).toBe(before + 40);
  await page.reload();
  await expect.poll(async () => (await panel.boundingBox())?.width).toBe(before + 40);
});
