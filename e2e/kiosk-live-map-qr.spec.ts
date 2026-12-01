import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});

async function loginDemoAdmin(page: import("@playwright/test").Page) {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
}

test("kiosk map pan pauses follow with QR visible, recenters via button, and resumes after idle", async ({
  page,
}) => {
  await loginDemoAdmin(page);
  await stubArcgisTiles(page);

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

  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        aircraft: [{ tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } }],
      }),
    });
  });

  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Demo" }),
    });
  });

  await page.addInitScript(() => {
    (window as unknown as { __fvKioskFollowIdleMs: number }).__fvKioskFollowIdleMs = 1200;
  });

  await page.goto("/club-screen.html", { waitUntil: "networkidle" });

  const qrWrap = page.locator("#qr-wrap");
  await expect(qrWrap).toBeVisible({ timeout: 10_000 });
  await expect(qrWrap.locator(".kiosk-qr-resize-handle")).toHaveCount(0);

  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await expect(kioskMap).toBeVisible({ timeout: 10_000 });

  const beforeUserLon = await kioskMap.getAttribute("data-user-center-lon");
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.move(mapBox.x + mapBox.width * 0.5, mapBox.y + mapBox.height * 0.7);
  await page.mouse.down();
  await page.mouse.move(mapBox.x + mapBox.width * 0.5 - 120, mapBox.y + mapBox.height * 0.7 - 40, {
    steps: 6,
  });
  await page.mouse.up();

  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  const recenter = page.locator("#btn-recenter-map");
  await expect(recenter).toBeVisible();

  await expect
    .poll(async () => kioskMap.getAttribute("data-user-center-lon"), { timeout: 5_000 })
    .not.toBe(beforeUserLon);

  await page.waitForTimeout(2500);
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  await expect(kioskMap).toHaveAttribute("data-user-view", "true");

  await recenter.click();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");

  await page.mouse.move(mapBox.x + mapBox.width * 0.4, mapBox.y + mapBox.height * 0.75);
  await page.mouse.down();
  await page.mouse.move(mapBox.x + mapBox.width * 0.4 + 80, mapBox.y + mapBox.height * 0.75 + 30, {
    steps: 5,
  });
  await page.mouse.up();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");

  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false", { timeout: 5_000 });
});

test("Ver todas resumes auto-follow after tail focus", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubArcgisTiles(page);
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
    });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Demo" }),
    });
  });
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        aircraft: [{ tail: "CC-AAA", pilotName: "Piloto", fix: { lat: -33.45, lon: -70.65 } }],
      }),
    });
  });
  await page.goto("/club-screen.html", { waitUntil: "networkidle" });
  const kioskMap = page.locator('[data-testid="kiosk-map"]');
  await page.locator('#map li button[data-tail="CC-AAA"]').click();
  await expect(kioskMap).toHaveAttribute("data-view", "focus");
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.move(mapBox.x + 80, mapBox.y + mapBox.height * 0.7);
  await page.mouse.down();
  await page.mouse.move(mapBox.x + 200, mapBox.y + mapBox.height * 0.7, { steps: 5 });
  await page.mouse.up();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true");
  await page.locator("#btn-view-all").click();
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "false");
  await expect(kioskMap).toHaveAttribute("data-user-view", "false");
});

test("admin edits QR layout on live screen; unattended kiosk hides handles", async ({ page }) => {
  await loginDemoAdmin(page);
  await stubArcgisTiles(page);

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

  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ aircraft: [] }) });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Demo" }),
    });
  });

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  const qrWrap = page.locator("#qr-wrap");
  await expect(qrWrap).toBeVisible();
  await expect(qrWrap.locator(".kiosk-qr-resize-handle")).toBeVisible();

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

  await page.reload({ waitUntil: "networkidle" });
  const after = await qrWrap.boundingBox();
  expect(after).not.toBeNull();
  if (before && after) {
    expect(after.width).toBeGreaterThan(before.width - 2);
  }

  await page.goto("/club-screen.html?kiosk=1", { waitUntil: "networkidle" });
  await expect(page.locator("#btn-edit-layout")).toHaveCount(0);
  await expect(page.locator(".kiosk-qr-resize-handle")).toHaveCount(0);
});