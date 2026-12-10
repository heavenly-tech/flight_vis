import { expect, test } from "@playwright/test";
import { stubArcgisTiles, STUB_TILE } from "./globe-csp-helpers";
import {
  expectKioskEditVisualizationSpanish,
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

function parseTerrainTile(url: string): boolean {
  return /elevation3d\.arcgis\.com/i.test(url) && !/f=pjson/i.test(url);
}

const GLOBE_HAZE_RGB = { r: 163, g: 184, b: 199 };

async function readKioskGlobeCenterRgb(
  page: import("@playwright/test").Page,
): Promise<{ r: number; g: number; b: number }> {
  return page.evaluate(async () => {
    window.__fvKioskGlobe?.requestRender?.();
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    });
    const canvas = document.querySelector('[data-testid="kiosk-map"] canvas') as HTMLCanvasElement | null;
    if (!canvas) return { r: 0, g: 0, b: 0 };
    const gl = canvas.getContext("webgl2") || canvas.getContext("webgl");
    if (!gl) return { r: 0, g: 0, b: 0 };
    const x = (canvas.width / 2) | 0;
    const y = (canvas.height / 2) | 0;
    const buf = new Uint8Array(4);
    gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, buf);
    return { r: buf[0], g: buf[1], b: buf[2] };
  });
}

function isNearGlobeHaze(rgb: { r: number; g: number; b: number }): boolean {
  return (
    Math.abs(rgb.r - GLOBE_HAZE_RGB.r) < 10 &&
    Math.abs(rgb.g - GLOBE_HAZE_RGB.g) < 10 &&
    Math.abs(rgb.b - GLOBE_HAZE_RGB.b) < 10
  );
}

async function settleGlobeAndZoom(page: import("@playwright/test").Page, kioskMap: import("@playwright/test").Locator) {
  await page.waitForTimeout(2_000);
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.wheel(mapBox.x + mapBox.width / 2, mapBox.y + mapBox.height / 2, 0, -180);
  await page.waitForTimeout(500);
  await page.mouse.wheel(mapBox.x + mapBox.width / 2, mapBox.y + mapBox.height / 2, 0, 120);
  await page.waitForTimeout(500);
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
  await expectKioskEditVisualizationSpanish(page);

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

test("draw window loads stubbed imagery and terrain tiles (20 km and 80 km)", async ({ page }) => {
  test.setTimeout(300_000);
  await loginDemoAdmin(page);
  await stubKioskDisplayApis(page);
  await page.route(/services\.arcgisonline\.com/i, async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "image/png",
      body: STUB_TILE,
    });
  });
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ aircraft: [] }),
    });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Club demo" }),
    });
  });

  const measureDrawKm = async (drawKm: number) => {
    await stubLayoutRoutes(page, drawKm);
    let imagery = 0;
    let terrain = 0;
    const onReq = (req: import("@playwright/test").Request) => {
      const url = req.url();
      if (parseImageryTile(url)) imagery += 1;
      if (parseTerrainTile(url)) terrain += 1;
    };
    page.on("request", onReq);
    await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "load", timeout: 90_000 });
    const kioskMap = page.locator('[data-testid="kiosk-map"]');
    const renderer = await waitForKioskMapReady(kioskMap);
    test.skip(renderer !== "cesium", "Tile draw-limit counts require the Cesium kiosk backend");
    await expect(kioskMap).toHaveAttribute("data-draw-distance-km", String(drawKm), { timeout: 15_000 });
    await settleGlobeAndZoom(page, kioskMap);
    try {
      await page.waitForResponse((r) => parseTerrainTile(r.url()) && r.status() === 200, {
        timeout: 20_000,
      });
      terrain += 1;
    } catch {
      // counted via onReq if tile traffic already happened
    }
    await page.waitForTimeout(4_000);
    page.off("request", onReq);
    const center = await readKioskGlobeCenterRgb(page);
    return { imagery, terrain, center, drawKm };
  };

  const at20 = await measureDrawKm(20);
  const at80 = await measureDrawKm(80);

  console.log(
    JSON.stringify({
      kioskDrawLimitTileRequests: {
        km20: { imagery: at20.imagery, terrain: at20.terrain },
        km80: { imagery: at80.imagery, terrain: at80.terrain },
      },
    }),
  );

  expect(at20.imagery, "20 km imagery tile requests").toBeGreaterThan(0);
  expect(at20.terrain, "20 km terrain tile requests").toBeGreaterThan(0);
  expect(at80.imagery, "80 km imagery tile requests").toBeGreaterThan(0);
  expect(at80.terrain, "80 km terrain tile requests").toBeGreaterThan(0);
  // cartographicLimit drives terrain fetches; live/stub imagery counts vary between navigations.
  expect(at80.terrain, "80 km terrain tile requests vs 20 km").toBeGreaterThanOrEqual(at20.terrain);
  expect(isNearGlobeHaze(at20.center), "20 km globe center pixel").toBe(false);
  expect(isNearGlobeHaze(at80.center), "80 km globe center pixel").toBe(false);
});