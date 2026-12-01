import { test, expect } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";
import { randomUUID } from "node:crypto";

test("account GPX import lists in globe library and opens in viewer", async ({ page }) => {
  test.setTimeout(90_000);
  await stubArcgisTiles(page);

  const login = await page.request.post("/api/account/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok(), "login").toBeTruthy();

  const trackName = "Track 20260918-115715";
  const gpx = `<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="http://flight_vis.local/gpx/1">
  <trk><name>${trackName}</name><trkseg>
    <trkpt lat="-33.45" lon="-70.65">
      <ele>1200</ele>
      <time>2024-06-01T14:00:00.000Z</time>
      <speed>22.5</speed>
      <fv:altRef>wgs84_ellipsoid</fv:altRef>
    </trkpt>
    <trkpt lat="-33.44" lon="-70.64">
      <ele>1210</ele>
      <time>2024-06-01T14:01:00.000Z</time>
      <speed>24.0</speed>
      <fv:altRef>wgs84_ellipsoid</fv:altRef>
    </trkpt>
  </trkseg></trk>
</gpx>`;

  const importRes = await page.request.post("/api/me/flights/import", {
    headers: {
      "Content-Type": "application/gpx+xml",
      "X-Flight-Uuid": randomUUID(),
    },
    data: gpx,
  });
  expect(importRes.status(), "import").toBe(201);
  const imported = (await importRes.json()) as { flightId: string };
  expect(imported.flightId.length).toBeGreaterThan(10);

  const listRes = await page.request.get("/api/flights");
  expect(listRes.ok()).toBeTruthy();
  const list = (await listRes.json()) as Array<{ slug: string; name: string }>;
  const row = list.find((f) => f.slug === imported.flightId);
  expect(row?.name).toBe(trackName);

  await page.goto("/", { waitUntil: "domcontentloaded" });
  const panel = page.locator("#library-panel");
  try {
    await panel.waitFor({ state: "visible", timeout: 8_000 });
  } catch {
    await page.click("#btn-library");
  }
  await expect(panel).toBeVisible({ timeout: 15_000 });
  const item = page.locator("#library-list .library-open", { hasText: trackName });
  await expect(item).toBeVisible({ timeout: 15_000 });
  await item.click();
  await expect(page.locator("#flight-name")).toContainText(trackName, { timeout: 20_000 });
  await expect(page.locator("#stat-dist")).not.toHaveText("—", { timeout: 20_000 });
});