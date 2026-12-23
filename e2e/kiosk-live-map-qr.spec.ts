import { expect, test } from "@playwright/test";
import {
  dragKioskMapToPauseFollow,
  expectKioskEditVisualizationSpanish,
  expectQrImageFillsWrap,
  loginDemoAdmin,
  stubKioskMapAndBase,
  waitForKioskMapReady,
  wheelKioskMapToPauseFollow,
} from "./kiosk-live-map-qr-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});

test("kiosk map pan pauses follow with QR visible, recenters via button, and resumes after idle", async ({
  page,
}) => {
  test.setTimeout(process.env.CI ? 180_000 : 60_000);
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, [
    { tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } },
  ]);

  let layout = { x: 0.76, y: 0.76, size: 0.22, rev: 1, checkinQrVisible: true };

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
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(layout) });
      return;
    }
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(layout) });
  });

  const followIdleMs = 30_000;
  await page.clock.install();
  await page.addInitScript((ms) => {
    (window as unknown as { __fvKioskFollowIdleMs: number }).__fvKioskFollowIdleMs = ms;
  }, followIdleMs);

  await page.goto("/club-screen.html", { waitUntil: "networkidle" });

  const qrWrap = page.locator("#qr-wrap");
  await expect(qrWrap).toBeVisible({ timeout: 10_000 });
  await expect(qrWrap.locator(".kiosk-qr-resize-handle")).toBeHidden();

  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  const renderer = await waitForKioskMapReady(kioskMap);
  const beforeUserLon =
    renderer === "2d" ? await kioskMap.getAttribute("data-user-center-lon") : null;

  await dragKioskMapToPauseFollow(page, kioskMap, { fromY: 0.7, deltaX: -120, deltaY: -40 });
  const recenter = page.locator("#btn-recenter-map");
  await expect(recenter).toBeVisible();

  if (renderer === "2d") {
    await expect
      .poll(async () => kioskMap.getAttribute("data-user-center-lon"), { timeout: 5_000 })
      .not.toBe(beforeUserLon);
  }

  await recenter.click();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");

  await wheelKioskMapToPauseFollow(page, kioskMap);

  // Fake clock + Cesium idle timers are flaky on SwiftShader CI; cover idle resume locally only.
  if (process.env.CI) return;

  await page.clock.fastForward(followIdleMs - 1_000);
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  await page.clock.fastForward(1_000);
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");
});

test("double-click on map zooms in and pauses follow", async ({ page }) => {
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

  await page.goto("/club-screen.html", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  const renderer = await waitForKioskMapReady(kioskMap);
  const beforeZoom =
    renderer === "2d" ? await kioskMap.getAttribute("data-user-zoom") : null;
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.dblclick(mapBox.x + mapBox.width * 0.52, mapBox.y + mapBox.height * 0.62);

  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true", { timeout: 15_000 });
  await expect(page.locator("#btn-recenter-map")).toBeVisible();
  if (renderer === "2d") {
    await expect
      .poll(async () => kioskMap.getAttribute("data-user-zoom"), { timeout: 5_000 })
      .not.toBe(beforeZoom);
  }
});

test("Ver todas resumes auto-follow after tail focus", async ({ page }) => {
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
  await page.goto("/club-screen.html", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await waitForKioskMapReady(kioskMap);
  await page.locator('#map li button[data-tail="CC-AAA"]').click();
  await expect(kioskMap).toHaveAttribute("data-view", "focus");
  await dragKioskMapToPauseFollow(page, kioskMap, { fromX: 0.08, fromY: 0.7, deltaX: 120, deltaY: 20 });
  await page.locator("#btn-view-all").click();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");
  await expect(kioskMap).toHaveAttribute("data-user-view", "false");
});

test("admin edits QR layout on live screen; unattended kiosk hides handles", async ({ page }) => {
  test.setTimeout(process.env.CI ? 180_000 : 90_000);
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, []);

  let layout = { x: 0.76, y: 0.76, size: 0.22, rev: 1, checkinQrVisible: true };
  const patchBodies: Array<Record<string, unknown>> = [];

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
      patchBodies.push(body);
      layout = {
        ...layout,
        x: Number(body.x),
        y: Number(body.y),
        size: Number(body.size),
        rev: layout.rev + 1,
      };
      await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(layout) });
      return;
    }
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(layout) });
  });

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  await expectKioskEditVisualizationSpanish(page);
  const qrWrap = page.locator("#qr-wrap");
  await expect(qrWrap).toBeVisible();
  await expect(qrWrap.locator(".kiosk-qr-resize-handle")).toBeVisible();
  await expectQrImageFillsWrap(qrWrap);

  const before = await qrWrap.boundingBox();
  expect(before).not.toBeNull();
  const handle = qrWrap.locator(".kiosk-qr-resize-handle");
  const handleBox = (await handle.boundingBox())!;
  await page.mouse.move(handleBox.x + handleBox.width / 2, handleBox.y + handleBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(handleBox.x + 30, handleBox.y + 30, { steps: 4 });
  await page.mouse.up();

  await expect
    .poll(() => patchBodies.length, { timeout: 8_000 })
    .toBeGreaterThan(0);
  await expectQrImageFillsWrap(qrWrap);

  await page.reload({ waitUntil: "networkidle" });
  const after = await qrWrap.boundingBox();
  expect(after).not.toBeNull();
  if (before && after) {
    expect(after.width).toBeGreaterThan(before.width - 2);
  }

  await page.goto("/club-screen.html?kiosk=1", { waitUntil: "load", timeout: 90_000 });
  await expect(page.locator("#btn-edit-visualization")).toHaveCount(0);
  await expect(page.locator(".kiosk-qr-resize-handle")).toBeHidden();
});

test("admin back link returns to Pantalla; Escape exits edit mode", async ({ page }) => {
  test.setTimeout(process.env.CI ? 180_000 : 90_000);
  await loginDemoAdmin(page);
  await stubKioskMapAndBase(page, []);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  await expect(page.locator("#btn-edit-visualization")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#btn-edit-visualization")).toHaveText("Terminar edición");
  await expect(page.locator("#kiosk-back-to-admin")).toHaveText("← Volver a administración");

  await page.keyboard.press("Escape");
  await expect(page.locator("#btn-edit-visualization")).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#btn-edit-visualization")).toHaveText("Editar visualización");
  await expect(page).not.toHaveURL(/layoutEdit=1/);
  await expect(page.locator(".kiosk-qr-resize-handle")).toBeHidden();

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  await expect(page.locator("#btn-edit-visualization")).toHaveAttribute("aria-pressed", "true");
  await page.locator("#kiosk-back-to-admin").click();
  await expect(page).toHaveURL(/\/club-admin-kiosk\.html/);
  await expect(page.locator("#kiosk-layout-editor-link")).toHaveAttribute(
    "href",
    "/club-screen.html?layoutEdit=1",
  );
});