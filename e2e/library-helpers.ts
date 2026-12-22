import { expect, type Locator, type Page } from "@playwright/test";

/** Boot may auto-open the library; otherwise #btn-library toggles visibility. */
export async function waitForLibraryPanelOpen(page: Page): Promise<Locator> {
  const panel = page.locator("#library-panel");
  await expect
    .poll(
      async () => {
        if (await panel.isVisible()) return true;
        await page.locator("#btn-library").click();
        return panel.isVisible();
      },
      { timeout: 30_000, intervals: [250, 500, 1000] },
    )
    .toBe(true);
  return panel;
}