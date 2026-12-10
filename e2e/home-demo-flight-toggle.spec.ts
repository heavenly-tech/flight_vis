import { expect, test, type Page } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" },
});

const pilotMe = {
  account: { id: "acc-demo-toggle", email: "pilot@demo.test" },
  activeMembershipId: "mem-pilot",
  memberships: [
    {
      id: "mem-pilot",
      name: "Club Demo",
      slug: "club-demo",
      status: "active",
      role: "pilot",
    },
  ],
};

const MIN_GPX =
  '<?xml version="1.0"?><gpx><trk><trkseg><trkpt lat="-33.4" lon="-70.6"><ele>1000</ele><time>2026-01-01T12:00:00Z</time></trkpt><trkpt lat="-33.41" lon="-70.61"><ele>1100</ele><time>2026-01-01T12:01:00Z</time></trkpt></trkseg></trk></gpx>';

async function stubDemoHome(page: Page, onDemoFlightGet?: () => void): Promise<void> {
  await page.route("**/api/account/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(pilotMe),
    });
  });
  await page.route("**/api/auth/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ authenticated: true, configured: true, canManageLibrary: true }),
    });
  });
  await page.route("**/api/admin/pending-counts", async (route) => {
    await route.fulfill({ status: 403, body: "forbidden" });
  });
  await page.route("**/api/club/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ clubName: "Club Demo", base: null, aircraft: [] }),
    });
  });
  await page.route("**/api/me/live-trails?*", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ trails: [] }),
    });
  });
  await page.route("**/api/me/flights", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ flights: [] }),
    });
  });
  await page.route("**/api/flights", async (route) => {
    if (route.request().method() !== "GET") return route.continue();
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([
        {
          slug: "vuelo-5",
          name: "Vuelo demo",
          fileName: "vuelo5.gpx",
          updatedAt: "2026-12-10T11:42:00.000Z",
          createdAt: "2026-12-10T11:42:00.000Z",
          size: 1200,
        },
        {
          slug: "mi-vuelo",
          name: "Mi vuelo",
          fileName: "track.igc",
          updatedAt: "2026-12-09T10:00:00.000Z",
          createdAt: "2026-12-09T10:00:00.000Z",
          size: 800,
        },
      ]),
    });
  });
  await page.route("**/api/flights/vuelo-5", async (route) => {
    onDemoFlightGet?.();
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        slug: "vuelo-5",
        name: "Vuelo demo",
        fileName: "vuelo5.gpx",
        track: MIN_GPX,
      }),
    });
  });
}

test("demo flight chip hides list row and skips map fetch until re-enabled", async ({ page }) => {
  await stubArcgisTiles(page);
  let demoFlightGets = 0;
  await stubDemoHome(page, () => {
    demoFlightGets += 1;
  });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("/home.html", { waitUntil: "domcontentloaded" });
  await page.getByRole("tab", { name: "Biblioteca" }).click();

  const toggle = page.locator("#home-demo-toggle");
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#home-demo-highlight-list")).toBeVisible();
  await expect(page.locator("#home-demo-highlight-list")).toContainText("Vuelo demo");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#home-demo-highlight-list")).toBeHidden();
  await expect(page.locator("#home-flight-list")).not.toContainText("Vuelo demo");

  const getsAfterHide = demoFlightGets;
  await expect
    .poll(() => demoFlightGets, { timeout: 2_000 })
    .toBe(getsAfterHide);

  await page.reload({ waitUntil: "domcontentloaded" });
  await page.getByRole("tab", { name: "Biblioteca" }).click();
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#home-demo-highlight-list")).toBeHidden();

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#home-demo-highlight-list")).toBeVisible();
});