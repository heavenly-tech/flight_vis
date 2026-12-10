import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { STUB_TILE } from "./globe-csp-helpers";
import {
  loginDemoAdmin,
  stubKioskMapAndBase,
  waitForKioskGlobeTilesSettled,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

const terrainServicePjson = fs.readFileSync(
  path.join(
    path.dirname(fileURLToPath(import.meta.url)),
    "fixtures/arcgis-terrain-imageserver-pjson.json",
  ),
  "utf8",
);

/** Register after stubKioskMapAndBase so this overrides stubArcgisTiles' `{}` metadata stub. */
async function stubKioskTerrainNetwork(page: import("@playwright/test").Page): Promise<void> {
  await page.route(/services\.arcgisonline\.com/i, async (route) => {
    await route.fulfill({ status: 200, contentType: "image/png", body: STUB_TILE });
  });
  await page.route(/elevation3d\.arcgis\.com/i, async (route) => {
    const url = route.request().url();
    if (/f=pjson/i.test(url)) {
      try {
        const response = await route.fetch();
        await route.fulfill({ response });
      } catch {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: terrainServicePjson,
        });
      }
      return;
    }
    if (/\/tilemap\//i.test(url)) {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: "{}",
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/octet-stream",
      body: Buffer.alloc(0),
    });
  });
}

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});
test.setTimeout(120_000);

function parseTerrainZoom(url: string): number | null {
  if (!/elevation3d\.arcgis\.com/i.test(url) || /f=pjson/i.test(url)) return null;
  const pathTile = url.match(/\/tile\/(\d+)\/\d+\/\d+/i);
  if (pathTile) return Number(pathTile[1]);
  const lods = url.match(/(?:level|lod|z)=([\d.]+)/i);
  if (lods) {
    const n = Number(lods[1]);
    return Number.isFinite(n) ? Math.round(n) : null;
  }
  return null;
}

test("kiosk globe refines terrain past coarse LOD with mocked tiles", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, []);
  await stubKioskTerrainNetwork(page);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });

  let maxTerrainZoom = -1;
  const noteTerrainUrl = (url: string) => {
    const level = parseTerrainZoom(url);
    if (level !== null && level > maxTerrainZoom) maxTerrainZoom = level;
  };
  page.on("request", (req) => noteTerrainUrl(req.url()));
  page.on("response", (res) => noteTerrainUrl(res.url()));

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "cesium", { timeout: 60_000 });

  await expect
    .poll(
      async () => {
        const mode = await page.evaluate(
          () => window.__fvKioskGlobe?.getTerrainMode?.() ?? "",
        );
        return mode === "arcgis";
      },
      { timeout: 120_000, intervals: [500, 1000, 2000] },
    )
    .toBe(true);

  await waitForKioskGlobeTilesSettled(page, { minZoom: 10, timeoutMs: 90_000 });

  await expect
    .poll(
      async () => {
        await page.evaluate(() => window.__fvKioskGlobe?.requestRender?.());
        const loaded = await page.evaluate(
          () => window.__fvKioskGlobe?.getTilesLoaded?.() ?? false,
        );
        return loaded || maxTerrainZoom >= 8;
      },
      { timeout: 90_000 },
    )
    .toBe(true);
});