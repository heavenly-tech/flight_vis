/**
 * Manual / agent artifact capture with REAL Cesium (no VITE_E2E_SKIP_GLOBE).
 * Run: FV_KIOSK_ARTIFACT_DIR=artifacts/kiosk npm run capture:kiosk-cesium
 * Split into independent tests so Playwright workers can capture in parallel.
 */
import { expect, test } from "@playwright/test";
import {
  KIOSK_ARTIFACT_DIR,
  loginDemoAdmin,
  saveKioskArtifactShot,
  stubKioskMapAndBase,
  stubKioskDisplayApis,
} from "./kiosk-live-map-qr-helpers";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
  viewport: { width: 1280, height: 720 },
});

async function waitForRealKioskGlobe(page: import("@playwright/test").Page) {
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await expect(kioskMap).toBeVisible({ timeout: 30_000 });
  await expect
    .poll(async () => kioskMap.getAttribute("data-map-renderer"), { timeout: 45_000 })
    .toBe("cesium");
  await expect
    .poll(() => kioskMap.locator("canvas").count(), { timeout: 45_000 })
    .toBeGreaterThan(0);
  if (await page.evaluate(() => Boolean(window.__fvKioskGlobe?.painted))) {
    await expect.poll(() => page.evaluate(() => window.__fvKioskGlobe?.painted === true)).toBe(true);
  } else {
    await page.waitForTimeout(2_500);
  }
  return kioskMap;
}

type Layout = { x: number; y: number; size: number; rev: number; checkinQrVisible: boolean };

async function stubKioskLayout(page: import("@playwright/test").Page, layout: Layout) {
  let current = { ...layout };
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(current),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    if (route.request().method() === "PATCH") {
      const body = route.request().postDataJSON() as typeof current;
      current = { ...current, ...body, rev: current.rev + 1 };
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(current),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(current),
    });
  });
}

async function prepareKioskPage(page: import("@playwright/test").Page) {
  test.skip(!KIOSK_ARTIFACT_DIR, "FV_KIOSK_ARTIFACT_DIR required");
  await stubArcgisTiles(page);
  await loginDemoAdmin(page);
  await stubKioskDisplayApis(page);
  await stubKioskLayout(page, {
    x: 0.76,
    y: 0.76,
    size: 0.22,
    rev: 1,
    checkinQrVisible: true,
  });
}

test("capture real Cesium kiosk default base screenshot", async ({ page }) => {
  await prepareKioskPage(page);
  await stubKioskMapAndBase(page, []);
  await page.goto("/club-screen.html?kiosk=1&e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForRealKioskGlobe(page);
  await saveKioskArtifactShot(page, "kiosk-cesium-default-base.png");
});

test("capture real Cesium kiosk aircraft-selected screenshot", async ({ page }) => {
  await prepareKioskPage(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-AAA", pilotName: "Piloto demo", fix: { lat: -33.45, lon: -70.65, alt: 1200 } },
    { tail: "CC-BBB", pilotName: "Otro", fix: { lat: -33.48, lon: -70.62 } },
  ]);
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = await waitForRealKioskGlobe(page);
  await page.locator('#map button[data-tail="CC-BBB"]').click();
  await expect(kioskMap).toHaveAttribute("data-view", "focus");
  await expect(kioskMap).toHaveAttribute("data-focused-tail", "CC-BBB");
  await page.waitForTimeout(800);
  await saveKioskArtifactShot(page, "kiosk-cesium-aircraft-selected.png");
});

test("capture real Cesium kiosk edit-layout screenshot", async ({ page }) => {
  await prepareKioskPage(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-DEM", pilotName: "Piloto demo", fix: { lat: -33.45, lon: -70.65 } },
  ]);
  await page.goto("/club-screen.html?layoutEdit=1&e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await waitForRealKioskGlobe(page);
  await expect(page.locator("#qr-wrap .kiosk-qr-resize-handle")).toBeVisible();
  await saveKioskArtifactShot(page, "kiosk-cesium-edit-visualization-over-3d.png");
});

test("capture real Cesium kiosk 2D WebGL-failure fallback screenshot", async ({ page }) => {
  await prepareKioskPage(page);
  await page.addInitScript(() => {
    (window as unknown as { __fvForceKiosk2d?: boolean }).__fvForceKiosk2d = true;
    const proto = HTMLCanvasElement.prototype;
    const orig = proto.getContext;
    proto.getContext = function (type: string, ...rest: unknown[]) {
      if (type === "webgl" || type === "webgl2" || type === "experimental-webgl") {
        return null;
      }
      return orig.apply(this, [type, ...rest] as never);
    };
  });
  await page.goto("/club-screen.html", { waitUntil: "networkidle" });
  const fallbackMap = page.locator('[data-testid="kiosk-map"]');
  await expect(fallbackMap).toHaveAttribute("data-map-renderer", "2d", { timeout: 20_000 });
  await expect
    .poll(() => fallbackMap.locator("img[data-tile]").count(), { timeout: 20_000 })
    .toBeGreaterThan(0);
  await saveKioskArtifactShot(page, "kiosk-2d-fallback-webgl-failed.png");
});
