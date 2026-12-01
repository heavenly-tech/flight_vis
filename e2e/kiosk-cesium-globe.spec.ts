import { expect, test } from "@playwright/test";
import {
  loginDemoAdmin,
  saveKioskArtifactShot,
  stubKioskMapAndBase,
} from "./kiosk-live-map-qr-helpers";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});

async function waitForKioskMap(page: import("@playwright/test").Page) {
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await expect(kioskMap).toBeVisible({ timeout: 20_000 });
  await expect
    .poll(async () => kioskMap.getAttribute("data-map-renderer"), { timeout: 20_000 })
    .toMatch(/^(cesium|2d)$/);
  return kioskMap;
}

test("kiosk loads Cesium globe, drag pauses follow, Recentrar returns to base", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } },
  ]);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = await waitForKioskMap(page);
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "cesium");

  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.move(mapBox.x + mapBox.width * 0.55, mapBox.y + mapBox.height * 0.65);
  await page.mouse.down();
  await page.mouse.move(mapBox.x + mapBox.width * 0.55 - 90, mapBox.y + mapBox.height * 0.65 + 35, {
    steps: 8,
  });
  await page.mouse.up();

  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  const recenter = page.locator("#btn-recenter-map");
  await expect(recenter).toBeVisible();

  await recenter.click();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");
  await saveKioskArtifactShot(page, "kiosk-cesium-default-base.png");
});

test("selecting an aircraft follows it on the globe", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } },
    { tail: "CC-BBB", pilotName: "Otro", fix: { lat: -33.48, lon: -70.62 } },
  ]);
  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  const kioskMap = await waitForKioskMap(page);

  await page.locator('#map button[data-tail="CC-BBB"]').click();
  await expect(kioskMap).toHaveAttribute("data-view", "focus");
  await expect(kioskMap).toHaveAttribute("data-focused-tail", "CC-BBB");
  await saveKioskArtifactShot(page, "kiosk-cesium-aircraft-selected.png");
});

test("forcing WebGL failure falls back to 2D tiles", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubArcgisTiles(page);
  await stubKioskMapAndBase(page, []);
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
  const kioskMap = await waitForKioskMap(page);
  await expect(kioskMap).toHaveAttribute("data-map-renderer", "2d");
  await expect
    .poll(() => kioskMap.locator("img[data-tile]").count(), { timeout: 15_000 })
    .toBeGreaterThan(0);
  await saveKioskArtifactShot(page, "kiosk-2d-fallback-webgl-failed.png");
});