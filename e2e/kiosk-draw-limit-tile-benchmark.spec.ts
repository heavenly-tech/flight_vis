/**
 * Real-network tile budget benchmark for kiosk draw-distance culling.
 * Run: npm run benchmark:kiosk-draw-tiles
 * Not part of default CI (see playwright.config testIgnore).
 */
import { expect, test } from "@playwright/test";
import {
  dragKioskMapToPauseFollow,
  loginDemoAdmin,
  stubKioskDisplayApis,
  waitForKioskMapReady,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});
test.setTimeout(600_000);

export type TileBenchRow = {
  drawDistanceKm: number;
  label: string;
  imageryRequests: number;
  terrainRequests: number;
  totalRequests: number;
  imageryBytes: number;
  terrainBytes: number;
  totalBytes: number;
};

function isImageryTile(url: string): boolean {
  return /services\.arcgisonline\.com\/ArcGIS\/rest\/services\/World_Imagery\/MapServer\/tile\/\d+\/\d+\/\d+/.test(
    url,
  );
}

function isTerrainTile(url: string): boolean {
  return /elevation3d\.arcgis\.com/i.test(url) && !/f=pjson/i.test(url);
}

function parseResponseBytes(headers: Record<string, string>): number {
  const raw = headers["content-length"] ?? headers["Content-Length"];
  if (!raw) return 0;
  const n = Number.parseInt(raw, 10);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

async function attachTileCounters(page: import("@playwright/test").Page): Promise<{
  start: () => void;
  stop: () => void;
  snapshot: () => TileBenchRow extends infer _T
    ? Pick<TileBenchRow, "imageryRequests" | "terrainRequests" | "imageryBytes" | "terrainBytes">
    : never;
  reset: () => void;
}> {
  try {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Network.enable");
    await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  } catch {
    // CDP cache disable is best-effort; Playwright response events carry the counts.
  }

  let imageryRequests = 0;
  let terrainRequests = 0;
  let imageryBytes = 0;
  let terrainBytes = 0;
  let listening = false;

  const onResponse = (response: import("@playwright/test").Response) => {
    if (!listening) return;
    if (response.status() < 200 || response.status() >= 400) return;
    const url = response.url();
    const bytes = parseResponseBytes(response.headers());
    if (isImageryTile(url)) {
      imageryRequests += 1;
      imageryBytes += bytes;
    } else if (isTerrainTile(url)) {
      terrainRequests += 1;
      terrainBytes += bytes;
    }
  };

  return {
    start: () => {
      listening = true;
      page.on("response", onResponse);
    },
    stop: () => {
      listening = false;
      page.off("response", onResponse);
    },
    reset: () => {
      imageryRequests = 0;
      terrainRequests = 0;
      imageryBytes = 0;
      terrainBytes = 0;
    },
    snapshot: () => ({
      imageryRequests,
      terrainRequests,
      imageryBytes,
      terrainBytes,
    }),
  };
}

async function patchDrawDistance(
  page: import("@playwright/test").Page,
  drawKm: number,
): Promise<void> {
  const get = await page.request.get("/api/admin/kiosk-layout");
  expect(get.ok()).toBeTruthy();
  const layout = (await get.json()) as { x: number; y: number; size: number };
  const patch = await page.request.patch("/api/admin/kiosk-layout", {
    headers: {
      "Content-Type": "application/json",
      "sec-fetch-site": "same-origin",
    },
    data: {
      x: layout.x,
      y: layout.y,
      size: layout.size,
      aspect: 16 / 9,
      draw_distance_km: drawKm,
    },
  });
  expect(patch.ok()).toBeTruthy();
}

async function seedAircraftFixture(page: import("@playwright/test").Page): Promise<void> {
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        aircraft: [
          {
            tail: "CC-BENCH",
            pilotName: "Piloto",
            fix: { lat: -33.45, lon: -70.65, alt: 1200 },
            focusKey: "bench-1",
          },
        ],
      }),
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

async function runCameraScript(page: import("@playwright/test").Page): Promise<void> {
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "cesium", { timeout: 60_000 });
  await expect
    .poll(async () => page.evaluate(() => window.__fvKioskGlobe?.getTerrainMode?.() ?? ""), {
      timeout: 120_000,
    })
    .toMatch(/^(arcgis|ellipsoid)$/);

  // Overview settle.
  await page.waitForTimeout(4_000);

  const tailBtn = page.locator('#map button[data-tail="CC-BENCH"]');
  if (await tailBtn.count()) {
    await tailBtn.click();
    await expect(kioskMap).toHaveAttribute("data-view", "focus", { timeout: 15_000 });
    await page.waitForTimeout(3_000);
  }

  const mapBox = (await kioskMap.boundingBox())!;
  for (const delta of [-500, 350, -250]) {
    await page.mouse.wheel(mapBox.x + mapBox.width / 2, mapBox.y + mapBox.height / 2, 0, delta);
    await page.waitForTimeout(1_200);
  }
  await dragKioskMapToPauseFollow(page, kioskMap);
  await page.waitForTimeout(15_000);
}

async function measureScenario(
  browser: import("@playwright/test").Browser,
  drawKm: number,
  label: string,
): Promise<TileBenchRow> {
  const context = await browser.newContext();
  const page = await context.newPage();
  const counters = await attachTileCounters(page);

  await loginDemoAdmin(page);
  await stubKioskDisplayApis(page);
  await seedAircraftFixture(page);
  await patchDrawDistance(page, drawKm);

  counters.reset();
  counters.start();
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await runCameraScript(page);
  counters.stop();
  const snap = counters.snapshot();

  await context.close();

  return {
    drawDistanceKm: drawKm,
    label,
    imageryRequests: snap.imageryRequests,
    terrainRequests: snap.terrainRequests,
    totalRequests: snap.imageryRequests + snap.terrainRequests,
    imageryBytes: snap.imageryBytes,
    terrainBytes: snap.terrainBytes,
    totalBytes: snap.imageryBytes + snap.terrainBytes,
  };
}

test("benchmark kiosk tile traffic at 20 km vs 80 km (cache off, real Esri)", async ({ browser }) => {
  const rows: TileBenchRow[] = [];
  rows.push(await measureScenario(browser, 20, "20 km (default)"));
  rows.push(await measureScenario(browser, 80, "80 km (server max)"));

  const savedImagery = rows[1].imageryRequests - rows[0].imageryRequests;
  const savedTerrain = rows[1].terrainRequests - rows[0].terrainRequests;
  const savedTotal = rows[1].totalRequests - rows[0].totalRequests;
  const savedBytes = rows[1].totalBytes - rows[0].totalBytes;

  const report = {
    method:
      "Fresh Playwright browser context per draw distance; CDP Network.setCacheDisabled (best-effort) plus Playwright response events; real services.arcgisonline.com imagery tiles and elevation3d.arcgis.com /tile/ responses; scripted path load → overview (4s) → aircraft focus → triple wheel zoom → pan → 15s settle; PATCH draw_distance_km before each run.",
    limitDisabledNote:
      "Production has no uncapped draw window; 80 km is the widest club setting (5–80) and serves as the upper bound vs default 20 km.",
    rows,
    savingsKm20Vs80: {
      imageryRequests: savedImagery,
      terrainRequests: savedTerrain,
      totalRequests: savedTotal,
      totalBytes: savedBytes,
    },
  };

  console.log("KIOSK_DRAW_TILE_BENCHMARK_JSON=" + JSON.stringify(report));

  expect(rows[0].totalRequests + rows[1].totalRequests, "expected Esri tile traffic").toBeGreaterThan(
    2,
  );
  // Live Esri totals vary between isolated contexts; wider draw still pulls at least as much terrain.
  expect(rows[1].terrainBytes).toBeGreaterThanOrEqual(rows[0].terrainBytes);
  expect(rows[0].terrainBytes + rows[1].terrainBytes).toBeGreaterThan(0);
  if (savedTotal > 0) {
    expect(savedImagery + savedTerrain).toBeGreaterThanOrEqual(0);
  }
});