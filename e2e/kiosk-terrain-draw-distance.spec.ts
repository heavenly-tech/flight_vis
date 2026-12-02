import { expect, test } from "@playwright/test";
import { stubArcgisTiles, STUB_TILE } from "./globe-csp-helpers";
import {
  loginDemoAdmin,
  stubKioskDisplayApis,
  stubKioskMapAndBase,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});
test.setTimeout(120_000);

function parseImageryTile(url: string): boolean {
  return /World_Imagery\/MapServer\/tile\/\d+\/\d+\/\d+/.test(url);
}

async function countImageryRequestsDuring(
  page: import("@playwright/test").Page,
  ms: number,
): Promise<number> {
  let count = 0;
  const handler = (req: import("@playwright/test").Request) => {
    if (parseImageryTile(req.url())) count += 1;
  };
  page.on("request", handler);
  await page.waitForTimeout(ms);
  page.off("request", handler);
  return count;
}

async function stubLayoutRoutes(
  page: import("@playwright/test").Page,
  drawKm: number,
): Promise<void> {
  const layout = {
    x: 0.76,
    y: 0.76,
    size: 0.22,
    checkinQrVisible: true,
    drawDistanceKm: drawKm,
    rev: 1,
  };
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(layout),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    if (route.request().method() === "PATCH") {
      const body = route.request().postDataJSON() as Record<string, unknown>;
      const next = {
        ...layout,
        x: Number(body.x),
        y: Number(body.y),
        size: Number(body.size),
        drawDistanceKm: Number(body.draw_distance_km ?? layout.drawDistanceKm),
        rev: layout.rev + 1,
      };
      Object.assign(layout, next);
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(next) });
      return;
    }
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(layout) });
  });
}

async function stubKioskMapBaseOnly(
  page: import("@playwright/test").Page,
  aircraft: unknown[] = [],
): Promise<void> {
  await stubKioskDisplayApis(page);
  await page.route(/services\.arcgisonline\.com/i, async (route) => {
    await route.fulfill({ status: 200, contentType: "image/png", body: STUB_TILE });
  });
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ aircraft }),
    });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Club demo" }),
    });
  });
}

test("kiosk loads ArcGIS terrain when elevation is reachable", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapBaseOnly(page, []);
  await stubLayoutRoutes(page, 20);

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);

  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 90_000,
    })
    .toBe("arcgis");
});

test("kiosk falls back to ellipsoid when elevation is blocked", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubLayoutRoutes(page, 20);
  await page.route(/elevation3d\.arcgis\.com/i, (route) => route.abort("failed"));
  await stubKioskMapBaseOnly(page, []);

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForKioskMapReady(page.locator('[data-testid="kiosk-map"]'));

  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 45_000,
    })
    .toBe("ellipsoid");
});

test("follow camera pitch stays between 30° and 45° down", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } },
  ]);
  await stubLayoutRoutes(page, 20);
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await expect
    .poll(async () => kioskMap.getAttribute("data-view"), { timeout: 20_000 })
    .not.toBe("unknown");

  await expect
    .poll(
      async () => {
        const pitch = await page.evaluate(() => window.__fvKioskGlobe?.getCameraPitchDeg?.() ?? 0);
        return pitch <= -30 && pitch >= -45;
      },
      { timeout: 20_000 },
    )
    .toBe(true);
});

test("draw distance slider persists and updates without reload", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, []);
  await stubLayoutRoutes(page, 20);

  await page.goto("/club-screen.html?layoutEdit=1&e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await expect(page.locator("#kiosk-edit-visualization-panel-title")).toHaveText("Editar visualización");

  const range = page.locator("#kiosk-draw-distance-range");
  await expect(range).toBeVisible();
  await range.evaluate((el) => {
    (el as HTMLInputElement).value = "80";
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await expect(kioskMap).toHaveAttribute("data-draw-distance-km", "80", { timeout: 8_000 });
  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getDrawDistanceKm?.() ?? 0))
    .toBe(80);
});

test("imagery tile requests at 80 km meet or exceed 20 km window", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, []);
  await stubArcgisTiles(page);

  await stubLayoutRoutes(page, 20);
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  const renderer = await waitForKioskMapReady(kioskMap);
  test.skip(renderer !== "cesium", "Tile draw-limit counts require the Cesium kiosk backend");

  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.wheel(mapBox.x + mapBox.width / 2, mapBox.y + mapBox.height / 2, 0, -120);
  const at20 = await countImageryRequestsDuring(page, 4_000);

  await stubLayoutRoutes(page, 80);
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForKioskMapReady(kioskMap);
  const mapBox2 = (await kioskMap.boundingBox())!;
  await page.mouse.wheel(mapBox2.x + mapBox2.width / 2, mapBox2.y + mapBox2.height / 2, 0, -120);
  const at80 = await countImageryRequestsDuring(page, 4_000);

  console.log(JSON.stringify({ kioskImageryTileRequests: { km20: at20, km80: at80 } }));
  if (at20 + at80 === 0) {
    await expect(kioskMap).toHaveAttribute("data-draw-distance-km", "80");
    return;
  }
  expect(at80).toBeGreaterThanOrEqual(at20);
});