import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({ locale: "es-CL", extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" } });

const PUBLIC_PAGES = [
  { path: "/login", name: "login" },
  { path: "/signup.html", name: "signup" },
  { path: "/app.html", name: "app" },
  { path: "/account-clubs.html", name: "account-clubs" },
  { path: "/home.html", name: "home" },
  { path: "/", name: "globe-home" },
  { path: "/live/sess-a11y", name: "globe-live" },
];

const ADMIN_PAGES = [
  { path: "/club-admin-map.html", name: "club-admin-map" },
  { path: "/club-admin-settings.html", name: "club-admin-settings" },
  { path: "/club-admin-kiosk.html", name: "club-admin-kiosk" },
];

async function loginDemoAdmin(page: import("@playwright/test").Page): Promise<void> {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
}

async function assertNoSeriousAxeViolations(
  page: import("@playwright/test").Page,
  path: string,
  name: string,
  testInfo: import("@playwright/test").TestInfo,
): Promise<void> {
  await page.goto(path);
  await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 30_000 });
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
    .analyze();
  const serious = results.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
  if (serious.length) {
    await testInfo.attach(`axe-${name}.json`, {
      body: JSON.stringify(serious, null, 2),
      contentType: "application/json",
    });
  }
  expect(serious, `a11y violations on ${path}`).toEqual([]);
}

for (const { path, name } of PUBLIC_PAGES) {
  test(`axe: ${name} has no serious or critical violations`, async ({ page }, testInfo) => {
    if (name === "home" || name.startsWith("globe")) {
      await stubArcgisTiles(page);
      if (name === "globe-live") {
        await page.addInitScript(() => {
          const fixes = [
            { t: 1_700_000_000_000, lat: -33.4, lon: -70.6, alt: 1200, alt_ref: "wgs84_ellipsoid" },
            { t: 1_700_000_001_000, lat: -33.41, lon: -70.61, alt: 1210, alt_ref: "wgs84_ellipsoid" },
          ];
          class MockEventSource {
            readyState = 1;
            url: string;
            private listeners = new Map<string, Array<(ev: MessageEvent) => void>>();
            constructor(url: string) {
              this.url = url;
              queueMicrotask(() => {
                for (const fix of fixes) {
                  this.emit("fix", JSON.stringify(fix));
                }
              });
            }
            addEventListener(type: string, fn: (ev: MessageEvent) => void): void {
              const list = this.listeners.get(type) ?? [];
              list.push(fn);
              this.listeners.set(type, list);
            }
            close(): void {}
            private emit(type: string, data: string): void {
              for (const fn of this.listeners.get(type) ?? []) {
                fn({ data } as MessageEvent);
              }
            }
          }
          globalThis.EventSource = MockEventSource as typeof EventSource;
          const auth = { authenticated: true, configured: true, canManageLibrary: true };
          const origFetch = globalThis.fetch.bind(globalThis);
          globalThis.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
            const url = String(input);
            if (url.includes("/api/live/sess-a11y/fixes")) {
              return new Response(JSON.stringify({ fixes }), { status: 200 });
            }
            if (url.includes("/api/auth/me")) {
              return new Response(JSON.stringify(auth), { status: 200 });
            }
            if (url.includes("/api/account/me")) {
              return new Response("{}", { status: 401 });
            }
            if (url.includes("/api/club/me")) {
              return new Response(JSON.stringify({ pilot: null }), { status: 200 });
            }
            return origFetch(input, init);
          };
        });
      }
    }
    if (name === "home") {
      await page.route("**/api/account/me", async (route) => {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({
            account: { id: "acc-a11y", email: "pilot@demo.test" },
            activeMembershipId: "m1",
            memberships: [{ id: "m1", name: "Club Demo", status: "active", role: "pilot" }],
          }),
        });
      });
      await page.route("**/api/club/map", async (route) => {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ clubName: "Club Demo", base: null, aircraft: [] }),
        });
      });
      await page.route("**/api/me/flights", async (route) => {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ flights: [] }),
        });
      });
      await page.route("**/api/me/live-trails?*", async (route) => {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ trails: [] }),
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
          ]),
        });
      });
    }
    await page.goto(path);
    await expect(page.locator("html")).toHaveClass(/\bjs\b/, { timeout: 30_000 });
    await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 30_000 });
    if (name === "globe-home") {
      await expect(page.locator("#globe-loading")).toBeHidden({ timeout: 60_000 });
    }
    if (name === "globe-live") {
      await expect(page.locator("#flight-name")).toHaveText(/Sesión en vivo|Live session/, {
        timeout: 60_000,
      });
    }
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    const serious = results.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    if (serious.length) {
      await testInfo.attach(`axe-${name}.json`, {
        body: JSON.stringify(serious, null, 2),
        contentType: "application/json",
      });
    }
    expect(serious, `a11y violations on ${path}`).toEqual([]);
  });
}

async function stubAdminMapEmpty(page: import("@playwright/test").Page): Promise<void> {
  await page.route("**/api/admin/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ aircraft: [] }),
    });
  });
  await page.route("**/api/admin/map/trails", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ trails: [] }),
    });
  });
}

test.describe("axe: club admin and kiosk (authenticated)", () => {
  test.beforeEach(async ({ page }) => {
    await loginDemoAdmin(page);
  });

  for (const { path, name } of ADMIN_PAGES) {
    test(`${name} has no serious or critical violations`, async ({ page }, testInfo) => {
      if (path === "/club-admin-map.html") {
        await stubAdminMapEmpty(page);
      }
      await assertNoSeriousAxeViolations(page, path, name, testInfo);
    });
  }

  test("club-screen has no serious or critical violations", async ({ page }, testInfo) => {
    await page.route("**/api/display/map", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ aircraft: [] }),
      });
    });
    await page.route("**/api/display/base", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Demo" }),
      });
    });
    await page.route("**/api/display/kiosk-layout", async (route) => {
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({ x: 0.76, y: 0.76, size: 0.22, checkinQrVisible: true }),
      });
    });
    await assertNoSeriousAxeViolations(page, "/club-screen.html", "club-screen", testInfo);
  });
});