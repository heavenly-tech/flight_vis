import { expect, test } from "@playwright/test";

test.describe.configure({ timeout: 120_000 });
test.use({ locale: "es-CL" });

const TINY_GPX = `<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1"><trk><name>Vuelo 5</name><trkseg>
<trkpt lat="-33.45" lon="-70.55"><ele>100</ele><time>2026-01-01T00:00:00Z</time></trkpt>
<trkpt lat="-33.46" lon="-70.56"><ele>200</ele><time>2026-01-01T00:01:00Z</time></trkpt>
</trkseg></trk></gpx>`;

async function denyGeolocation(page: import("@playwright/test").Page): Promise<void> {
  await page.addInitScript(() => {
    const geo = {
      getCurrentPosition(_success: PositionCallback, error?: PositionErrorCallback) {
        error?.({
          code: 1,
          message: "denied",
          PERMISSION_DENIED: 1,
          POSITION_UNAVAILABLE: 2,
          TIMEOUT: 3,
        } as GeolocationPositionError);
      },
    };
    Object.defineProperty(navigator, "geolocation", { configurable: true, value: geo });
  });
}

test("signed-out home draws public flights and falls back to the demo only when the feed is empty", async ({
  page,
}) => {
  await denyGeolocation(page);
  const trailUrls: string[] = [];
  let demoRequests = 0;
  let mode: "empty" | "live" = "empty";

  await page.route("**/api/public/live-trails**", async (route) => {
    trailUrls.push(route.request().url());
    const flights =
      mode === "live"
        ? [
            {
              flightId: "live-1",
              tail: "CC-LIVE",
              tailSource: "club",
              points: [
                [1_700_000_000_000, -33.45, -70.55, 1000],
                [1_700_000_030_000, -33.46, -70.56, 1100],
              ],
            },
          ]
        : [];
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ flights }),
    });
  });
  await page.route("**/api/flights/vuelo-5", async (route) => {
    demoRequests += 1;
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        slug: "vuelo-5",
        name: "Vuelo 5",
        fileName: "vuelo5.gpx",
        trimStartMs: null,
        trimEndMs: null,
        tags: [],
        updatedAt: "2026-01-01T00:00:00Z",
        track: TINY_GPX,
      }),
    });
  });
  await page.route("**/samples/vuelo5.gpx", async (route) => {
    demoRequests += 1;
    await route.fulfill({
      status: 200,
      contentType: "application/gpx+xml",
      body: TINY_GPX,
    });
  });

  await page.goto("/");
  await expect(page.locator("#flight-name")).toHaveText("Vuelo 5", { timeout: 90_000 });
  await expect(page.locator("#low-alt-toggle")).toBeHidden();
  expect(demoRequests).toBeGreaterThan(0);
  expect(trailUrls.length).toBeGreaterThan(0);
  expect(trailUrls[0]).toContain("lat=-33.456");
  expect(trailUrls[0]).toContain("lon=-70.548");
  expect(trailUrls[0]).not.toContain("min_agl_ft");

  mode = "live";
  demoRequests = 0;
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect(page.locator("#flight-name")).toHaveText("CC-LIVE", { timeout: 20_000 });
  expect(demoRequests).toBe(0);
});

test("signed-in home shows the low-altitude toggle and requests min_agl_ft=0 when it is on", async ({
  page,
}) => {
  await denyGeolocation(page);
  const trailUrls: string[] = [];
  await page.route("**/api/auth/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        authenticated: true,
        configured: true,
        canManageLibrary: false,
        legacyAuthenticated: false,
      }),
    });
  });
  await page.route("**/api/account/me", async (route) => {
    await route.fulfill({ status: 401, contentType: "application/json", body: "{}" });
  });
  await page.route("**/api/club/me", async (route) => {
    await route.fulfill({ status: 401, contentType: "application/json", body: "{}" });
  });
  await page.route("**/api/public/live-trails**", async (route) => {
    trailUrls.push(route.request().url());
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        flights: [
          {
            flightId: "live-1",
            tail: "CC-LOW",
            tailSource: "pilot",
            points: [[1_700_000_000_000, -33.45, -70.55, 200]],
          },
        ],
      }),
    });
  });
  await page.route("**/api/flights/vuelo-5", async (route) => {
    await route.fulfill({ status: 404, contentType: "application/json", body: "{}" });
  });

  await page.goto("/");
  await expect(page.locator("#low-alt-toggle")).toBeVisible({ timeout: 90_000 });
  await expect(page.locator("#flight-name")).toHaveText(/CC-LOW/, { timeout: 20_000 });
  expect(trailUrls.some((url) => url.includes("min_agl_ft"))).toBe(false);

  await page.locator("#low-alt-input").check();
  await expect.poll(() => trailUrls.some((url) => url.includes("min_agl_ft=0"))).toBe(true);
});
