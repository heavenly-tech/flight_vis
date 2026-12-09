import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";
import {
  loginDemoAdmin,
  stubKioskMapAndBase,
  waitForKioskGlobeTilesSettled,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});
test.setTimeout(120_000);

function parseTerrainZoom(url: string): number | null {
  const pathTile = url.match(/\/tile\/(\d+)\/\d+\/\d+(?:\?|$)/i);
  if (pathTile) return Number(pathTile[1]);
  const lods = url.match(/(?:level|lod|z)=([\d.]+)/i);
  if (lods) {
    const n = Number(lods[1]);
    return Number.isFinite(n) ? Math.round(n) : null;
  }
  const mesh = url.match(/\/(\d{1,2})\/\d+\/\d+\.(?:terrain|json)/i);
  if (mesh) return Number(mesh[1]);
  return null;
}

test("kiosk globe refines terrain past coarse LOD with mocked tiles", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubArcgisTiles(page);
  await stubKioskMapAndBase(page, []);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });

  let maxTerrainZoom = -1;
  page.on("request", (req) => {
    if (!/elevation3d\.arcgis\.com/i.test(req.url())) return;
    const level = parseTerrainZoom(req.url());
    if (level !== null && level > maxTerrainZoom) maxTerrainZoom = level;
  });

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "cesium", { timeout: 60_000 });

  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 90_000,
    })
    .toBe("arcgis");

  await waitForKioskGlobeTilesSettled(page, { minZoom: 10, timeoutMs: 90_000 });

  await expect
    .poll(
      async () => {
        const loaded = await page.evaluate(
          () => window.__fvKioskGlobe?.getTilesLoaded?.() ?? false,
        );
        return loaded || maxTerrainZoom >= 12;
      },
      { timeout: 60_000 },
    )
    .toBe(true);
});