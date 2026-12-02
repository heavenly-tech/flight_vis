import fs from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import {
  loginDemoAdmin,
  saveKioskArtifactShot,
  stubKioskMapAndBase,
  stubKioskDisplayApis,
  KIOSK_ARTIFACT_DIR,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
  video: "on",
  viewport: { width: 1280, height: 720 },
});

test("writes kiosk PR screenshots to artifact dir", async ({ page }) => {
  test.skip(!KIOSK_ARTIFACT_DIR, "FV_KIOSK_ARTIFACT_DIR or /opt/cursor/artifacts required");

  let layout = { x: 0.76, y: 0.76, size: 0.22, rev: 1, checkinQrVisible: true };
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-DEM", pilotName: "Piloto demo", fix: { lat: -33.45, lon: -70.65 } },
  ]);
  await stubKioskDisplayApis(page);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(layout),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    if (route.request().method() === "PATCH") {
      const body = route.request().postDataJSON() as typeof layout;
      layout = { ...layout, ...body, rev: layout.rev + 1 };
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(layout),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(layout),
    });
  });

  await page.goto("/club-screen.html?kiosk=1&e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await expect(page.locator("#qr-wrap")).toBeVisible({ timeout: 10_000 });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await expect
    .poll(() => kioskMap.getAttribute("data-map-renderer"), { timeout: 20_000 })
    .toBe("cesium");
  await expect(page.locator(".kiosk-qr-resize-handle")).toBeHidden();
  await saveKioskArtifactShot(page, "kiosk-01-unattended-kiosk.png");

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  const qrWrap = page.locator("#qr-wrap");
  await expect(qrWrap.locator(".kiosk-qr-resize-handle")).toBeVisible();
  await saveKioskArtifactShot(page, "kiosk-02-edit-visualization-handles.png");

  const handle = qrWrap.locator(".kiosk-qr-resize-handle");
  const handleBox = (await handle.boundingBox())!;
  await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(handleBox.x + 36, handleBox.y + 36, { steps: 5 });
  await page.mouse.up();
  await expect.poll(() => layout.size, { timeout: 8_000 }).toBeGreaterThan(0.22 - 0.01);
  await page.waitForTimeout(500);
  await saveKioskArtifactShot(page, "kiosk-03-after-qr-resize.png");

  await page.goto("/club-screen.html?e2eGlobeHooks=1", { waitUntil: "networkidle" });
  await expect(kioskMap).toBeVisible({ timeout: 10_000 });
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.move(mapBox.x + mapBox.width * 0.55, mapBox.y + mapBox.height * 0.72);
  await page.mouse.down();
  await page.mouse.move(mapBox.x + mapBox.width * 0.55 - 140, mapBox.y + mapBox.height * 0.72 - 50, {
    steps: 8,
  });
  await page.mouse.up();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  await expect(page.locator("#btn-recenter-map")).toBeVisible();
  await saveKioskArtifactShot(page, "kiosk-04-map-pan-recentrar.png");

});

test.afterEach(async ({ page }, testInfo) => {
  if (!KIOSK_ARTIFACT_DIR) return;
  const video = page.video();
  if (!video) return;
  const src = await video.path();
  const dest = path.join(KIOSK_ARTIFACT_DIR, "kiosk-live-map-qr-demo.webm");
  if (src && fs.existsSync(src) && fs.statSync(src).size > 0) {
    fs.copyFileSync(src, dest);
    await testInfo.attach("kiosk-live-map-qr-demo", {
      path: dest,
      contentType: "video/webm",
    });
  }
});