/**
 * Real Esri terrain/imagery for kiosk globe artifacts (Rust :8080, no tile stub on success path).
 */
import { expect, test } from "@playwright/test";
import {
  installCspObservers,
  loginDemoAdmin,
  saveKioskArtifactShot,
  stubKioskArtifactQrLayout,
  stubKioskDisplayApis,
  waitForKioskGlobeTilesSettled,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
  viewport: { width: 1280, height: 720 },
});
test.setTimeout(600_000);

let artifactCaptureMaxImageryZoom: number | null = null;

test("kiosk 3D terrain and visualization-edit screenshots", async ({ page }) => {
  const { consoleErrors, pageErrors } = installCspObservers(page);
  await loginDemoAdmin(page);
  await stubKioskDisplayApis(page);
  await stubKioskArtifactQrLayout(page);

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "domcontentloaded" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);

  await page.waitForResponse(
    (res) => res.url().includes("elevation3d.arcgis.com") && res.status() === 200,
    { timeout: 120_000 },
  );
  await page.waitForResponse(
    (res) =>
      res.url().includes("/World_Imagery/MapServer/tile/") &&
      res.status() === 200,
    { timeout: 120_000 },
  );
  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 120_000,
    })
    .toBe("arcgis");
  await page.waitForTimeout(1_500);
  const settledMain = await waitForKioskGlobeTilesSettled(page);
  artifactCaptureMaxImageryZoom = settledMain.maxImageryZoom;
  const qrBoxMain = await page.locator("#qr-wrap").boundingBox();
  if (qrBoxMain) {
    expect(qrBoxMain.height).toBeGreaterThan(150);
    expect(qrBoxMain.height).toBeLessThan(200);
  }
  await saveKioskArtifactShot(page, "kiosk-3d-terrain.png");

  await page.route(/elevation3d\.arcgis\.com/i, (route) => route.abort("failed"));
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForKioskMapReady(kioskMap);
  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 45_000,
    })
    .toBe("ellipsoid");
  await waitForKioskGlobeTilesSettled(page, { holdMs: 1_500 });
  const qrBoxFallback = await page.locator("#qr-wrap").boundingBox();
  if (qrBoxFallback) {
    expect(qrBoxFallback.height).toBeGreaterThan(150);
    expect(qrBoxFallback.height).toBeLessThan(200);
  }
  await saveKioskArtifactShot(page, "kiosk-3d-terrain-fallback.png");

  await page.unroute(/elevation3d\.arcgis\.com/i);
  await page.goto("/club-screen.html?layoutEdit=1&e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForKioskMapReady(kioskMap);
  await expect(page.locator("#kiosk-edit-visualization-panel-title")).toHaveText("Editar visualización");
  await expect(page.locator("#kiosk-draw-distance-range")).toBeVisible();
  await waitForKioskGlobeTilesSettled(page);

  const range = page.locator("#kiosk-draw-distance-range");
  await range.evaluate((el) => {
    (el as HTMLInputElement).value = "80";
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await expect(kioskMap).toHaveAttribute("data-draw-distance-km", "80", { timeout: 15_000 });
  await page.waitForTimeout(2_000);
  const settledEdit = await waitForKioskGlobeTilesSettled(page, { timeoutMs: 60_000 });
  if (settledEdit.maxImageryZoom !== null) {
    artifactCaptureMaxImageryZoom = Math.max(
      artifactCaptureMaxImageryZoom ?? 0,
      settledEdit.maxImageryZoom,
    );
  }
  const qrBoxEdit = await page.locator("#qr-wrap").boundingBox();
  if (qrBoxEdit) {
    expect(qrBoxEdit.height).toBeGreaterThan(150);
    expect(qrBoxEdit.height).toBeLessThan(200);
  }
  await saveKioskArtifactShot(page, "kiosk-edit-draw-distance.png");

  test.info().attach("artifact-max-imagery-zoom", {
    body: String(artifactCaptureMaxImageryZoom ?? "unknown"),
    contentType: "text/plain",
  });

  expect(consoleErrors.filter((e) => /Content Security Policy/i.test(e))).toEqual([]);
  expect(pageErrors.filter((e) => /Content Security Policy|Refused to connect/i.test(e))).toEqual([]);
});