import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({ locale: "es-CL" });

test("Space and T ignore focused buttons and selects on the globe", async ({ page }) => {
  await stubArcgisTiles(page);
  await page.goto("/vuelo-5");
  await expect(page.locator("#flight-name")).not.toHaveText(/Cargando|Loading/, { timeout: 60_000 });

  await page.locator("#btn-more").click();
  const play = page.locator("#btn-play");
  const speed = page.locator("#play-speed");
  const before = await play.innerText();

  await speed.focus();
  await page.keyboard.press(" ");
  await expect(play).toHaveText(before);

  await page.locator("#btn-follow").focus();
  await page.keyboard.press("t");
  await expect(page.locator("#tag-dialog")).toBeHidden();
});