import { expect, test } from "@playwright/test";
import pkg from "../package.json" with { type: "json" };

for (const width of [390, 1440]) {
  test.describe(`${width}px chrome`, () => {
    test.use({ viewport: { width, height: 800 } });

    for (const [name, path, root] of [
      ["home", "?mock#/", ".home-head"],
      ["map", "?mock#/p/shop", ".toolbar"],
    ] as const) {
      test(`${name} shows the logo, the UI version and a working theme picker`, async ({
        page,
      }) => {
        await page.goto(path);
        const head = page.locator(root);
        await expect(head.locator("img.logo")).toBeVisible();
        await expect(head.locator(".versions")).toHaveText(`ui ${pkg.version}`);
        await head.locator(".theme-picker button[aria-haspopup]").click();
        await page.getByRole("button", { name: "Light", exact: true }).click();
        await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
      });
    }

    test("favicon, touch icon and manifest are linked", async ({ page }) => {
      await page.goto("?mock#/");
      for (const href of ["./favicon.svg", "./apple-touch-icon.png", "./manifest.webmanifest"]) {
        const res = await page.request.get(href);
        expect(res.ok(), href).toBe(true);
      }
    });
  });
}
