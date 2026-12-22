import { expect, test, type Page } from "@playwright/test";

test.describe.configure({ timeout: 120_000 });
test.use({ locale: "es-CL" });

const FLIGHT_ID = "11111111-2222-4333-8444-555555555555";

async function signedIn(page: Page): Promise<void> {
  await page.route("**/api/auth/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        authenticated: true,
        configured: true,
        canManageLibrary: true,
        legacyAuthenticated: true,
      }),
    });
  });
  await page.route("**/api/account/me", async (route) => {
    await route.fulfill({ status: 401, contentType: "application/json", body: "{}" });
  });
  await page.route("**/api/club/me", async (route) => {
    await route.fulfill({ status: 401, contentType: "application/json", body: "{}" });
  });
}

test("/live does not fall through to the vuelo-5 demo when there are no flights", async ({
  page,
}) => {
  await signedIn(page);
  let demoRequests = 0;
  await page.route("**/api/live", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ sessions: [] }),
    });
  });
  await page.route("**/api/flights/vuelo-5", async (route) => {
    demoRequests += 1;
    await route.fulfill({ status: 404, contentType: "application/json", body: "{}" });
  });
  await page.route("**/samples/vuelo5.gpx", async (route) => {
    demoRequests += 1;
    await route.abort();
  });

  await page.goto("/live");
  await expect(page.locator("#live-list-empty")).toBeVisible({ timeout: 90_000 });
  await expect(page.locator("#live-list-empty")).toHaveText(
    "No tienes vuelos en vivo en este momento.",
  );
  expect(demoRequests).toBe(0);
});

test("/live lists legacy and flight sources and opens both through the same fixes route", async ({
  page,
}) => {
  await signedIn(page);
  const fixUrls: string[] = [];
  await page.addInitScript(() => {
    class MockEventSource {
      static CONNECTING = 0;
      static OPEN = 1;
      static CLOSED = 2;
      readyState = MockEventSource.OPEN;
      url: string;
      onerror: (() => void) | null = null;
      constructor(url: string) {
        this.url = url;
      }
      addEventListener(): void {}
      close(): void {
        this.readyState = MockEventSource.CLOSED;
      }
    }
    globalThis.EventSource = MockEventSource as typeof EventSource;
  });
  await page.route("**/api/live**", async (route) => {
    const url = route.request().url();
    if (url.includes("/fixes")) {
      fixUrls.push(url);
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          fixes: [
            { t: 1_700_000_000_000, lat: -33.4, lon: -70.6, alt: 1200, alt_ref: "wgs84_ellipsoid" },
            { t: 1_700_000_001_000, lat: -33.41, lon: -70.61, alt: 1210, alt_ref: "wgs84_ellipsoid" },
          ],
        }),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        sessions: [
          {
            id: "sess-legacy",
            device: "Teléfono",
            phase: "active",
            started_at: 1,
            fix_count: 2,
          },
          {
            id: FLIGHT_ID,
            device: "CC-OWN",
            phase: "active",
            started_at: 2,
            fix_count: 3,
            source: "flight",
          },
        ],
      }),
    });
  });

  await page.goto("/live");
  const legacy = page.locator("#live-list-items button[data-source='legacy']");
  const flight = page.locator(`#live-list-items button[data-source='flight']`);
  await expect(legacy).toBeVisible({ timeout: 90_000 });
  await expect(flight).toBeVisible();
  await expect(legacy).toHaveAttribute("data-live-id", "sess-legacy");
  await expect(flight).toHaveAttribute("data-live-id", FLIGHT_ID);
  await flight.click();
  await expect.poll(() => fixUrls.some((url) => url.includes(`/api/live/${FLIGHT_ID}/fixes`))).toBe(
    true,
  );
});

test("/live prompts sign-in when the live list returns 401", async ({ page }) => {
  await signedIn(page);
  await page.route("**/api/live", async (route) => {
    await route.fulfill({
      status: 401,
      contentType: "application/json",
      body: JSON.stringify({ error: "unauthorized" }),
    });
  });

  await page.goto("/live");
  await page.waitForURL(/\/login\?/, { timeout: 90_000 });
  expect(page.url()).toContain("next=%2Flive");
});
