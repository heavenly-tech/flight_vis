/**
 * Real Esri tiles over production Globe CSP (Rust :8080). No stubArcgisTiles.
 * Saves kiosk-3d-with-tiles.png / kiosk-2d-with-tiles.png when FV_KIOSK_ARTIFACT_DIR is set.
 */
import { expect, test } from "@playwright/test";
import {
  installForceKiosk2d,
  installCspObservers,
  loginDemoAdmin,
  stubKioskDisplayApis,
  saveKioskArtifactShot,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});
test.setTimeout(180_000);

test("club-screen loads Esri imagery under Globe CSP (3D and 2D)", async ({ page }) => {
  const { consoleErrors, pageErrors } = installCspObservers(page);
  await loginDemoAdmin(page);
  await stubKioskDisplayApis(page);

  const cspPromise = page.waitForResponse(
    (res) =>
      res.url().includes("/club-screen.html") && res.status() === 200,
    { timeout: 30_000 },
  );

  await page.goto("/club-screen.html", { waitUntil: "domcontentloaded" });
  const doc = await cspPromise;
  const csp = doc.headers()["content-security-policy"] ?? "";
  expect(csp).toContain("https://services.arcgisonline.com");
  expect(csp).toMatch(/connect-src[^;]*https:\/\/services\.arcgisonline\.com/);
  expect(csp).toMatch(/img-src[^;]*https:\/\/services\.arcgisonline\.com/);
  expect(csp).toContain("worker-src 'self' blob:");

  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  const renderer = await waitForKioskMapReady(kioskMap);
  expect(renderer).toBe("cesium");

  await page.waitForResponse(
    (res) =>
      res.url().includes("services.arcgisonline.com") &&
      res.url().includes("/World_Imagery/MapServer/tile/") &&
      res.status() === 200,
    { timeout: 90_000 },
  );
  await page.waitForTimeout(2_000);
  await saveKioskArtifactShot(page, "kiosk-3d-with-tiles.png");

  await installForceKiosk2d(page);
  await page.goto("/club-screen.html", { waitUntil: "networkidle" });
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "2d", { timeout: 30_000 });

  await expect
    .poll(
      async () => {
        const img = kioskMap.locator("img[data-tile]").first();
        const complete = await img.evaluate((el: HTMLImageElement) => el.complete && el.naturalWidth > 64);
        return complete;
      },
      { timeout: 60_000 },
    )
    .toBe(true);

  await saveKioskArtifactShot(page, "kiosk-2d-with-tiles.png");

  expect(consoleErrors, "CSP console errors").toEqual([]);
  expect(pageErrors.filter((e) => /Content Security Policy|Refused to connect/i.test(e))).toEqual([]);
});