import { expect, test, type Page } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" },
});

async function loginAccount(page: Page, email: string, password = "password12"): Promise<void> {
  const res = await page.request.post("/api/account/login", {
    headers: { Accept: "application/json" },
    data: { email, password },
  });
  expect(res.ok()).toBeTruthy();
}

const pilotMe = {
  account: { email: "pilot@demo.test" },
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

const adminMe = {
  account: { email: "admin@demo.test" },
  activeMembershipId: "mem-admin",
  memberships: [
    {
      id: "mem-admin",
      name: "Club Demo",
      slug: "club-demo",
      status: "active",
      role: "admin",
    },
  ],
};

const noClubMe = {
  account: { email: "solo@demo.test" },
  activeMembershipId: null,
  memberships: [],
};

const pendingMe = {
  account: { email: "pending@demo.test" },
  activeMembershipId: "mem-pend",
  memberships: [
    {
      id: "mem-pend",
      name: "Club Demo",
      slug: "club-demo",
      status: "pending",
      role: "pilot",
    },
  ],
};

async function waitHomeReady(page: Page): Promise<void> {
  await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 30_000 });
}

async function stubHomeApis(
  page: Page,
  me: typeof pilotMe,
  opts: { adminPending?: number; clubMapOk?: boolean } = {},
): Promise<void> {
  await page.route("**/api/club/i18n/context", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ userLocale: "es", clubDefaultLocale: "es", resolvedLocale: "es" }),
    });
  });
  await page.route("**/api/account/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(me),
    });
  });
  await page.route("**/api/auth/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        authenticated: true,
        configured: true,
        canManageLibrary: me.memberships.length > 0 && me.memberships[0]?.status !== "pending",
      }),
    });
  });
  await page.route("**/api/admin/pending-counts", async (route) => {
    await route.fulfill({
      status: me.memberships[0]?.role === "admin" ? 200 : 403,
      contentType: "application/json",
      body: JSON.stringify({ pilots: 0, accessRequests: opts.adminPending ?? 0 }),
    });
  });
  await page.route("**/api/club/map", async (route) => {
    if (opts.clubMapOk === false) {
      await route.fulfill({ status: 403, body: "forbidden" });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        clubName: "Club Demo",
        base: { icao: "DEMO", lat: -33.4, lon: -70.6 },
        aircraft: [
          {
            tail: "D-EMA",
            pilotName: "Piloto Demo",
            fix: { lat: -33.41, lon: -70.61, alt: 1800, speed: 45 },
          },
        ],
      }),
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
      body: JSON.stringify({
        flights: [{ id: "flt-1", tail: "Térmico Cerro Demo", status: "ended" }],
      }),
    });
  });
  await page.route("**/api/flights", async (route) => {
    if (route.request().method() !== "GET") return route.continue();
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify([
        {
          slug: "vuelo-demo",
          name: "Térmico Cerro Demo",
          fileName: "demo.igc",
          updatedAt: "2026-12-10T11:42:00.000Z",
          createdAt: "2026-12-10T11:42:00.000Z",
          size: 1200,
        },
      ]),
    });
  });
}

test("home pilot shows shell, live map, and recent panel", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("fv-home-map-mode", "live"));
  await stubArcgisTiles(page);
  await stubHomeApis(page, pilotMe);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("/home.html", { waitUntil: "domcontentloaded" });
  await waitHomeReady(page);
  await expect(page.locator(".app-shell-nav a.is-active")).toHaveText("Mapa en vivo");
  await expect(page.locator("#home-flight-panel")).toBeVisible();
  await expect(page.locator("#home-map-tile")).toBeVisible();
  await expect(page.locator("#home-flight-panel")).toContainText("Mis vuelos recientes");
});

test("home admin shows administrar nav link", async ({ page }) => {
  await stubArcgisTiles(page);
  await stubHomeApis(page, adminMe, { adminPending: 2 });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto("/home.html", { waitUntil: "domcontentloaded" });
  await waitHomeReady(page);
  await expect(page.getByRole("link", { name: /Administrar/ })).toBeVisible();
  await expect(page.locator("#home-admin-attention")).toBeVisible();
});

test("home no club shows join card", async ({ page }) => {
  await stubArcgisTiles(page);
  await stubHomeApis(page, noClubMe);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/home.html", { waitUntil: "domcontentloaded" });
  await waitHomeReady(page);
  await expect(page.locator("#home-empty-noclub")).toBeVisible();
  await expect(page.locator("#home-empty-noclub")).toContainText("Únete a tu club");
  await expect(page.locator(".app-shell-tabbar")).toBeVisible();
});

test("home pending shows approval steps", async ({ page }) => {
  await stubArcgisTiles(page);
  await stubHomeApis(page, pendingMe);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto("/home.html", { waitUntil: "domcontentloaded" });
  await waitHomeReady(page);
  await expect(page.locator("#home-empty-pending")).toBeVisible();
  await expect(page.locator("#home-pending-title")).toContainText(/Esperando aprobación de Club Demo/);
});

test("password login redirects to home by default", async ({ page }) => {
  await stubArcgisTiles(page);
  await loginAccount(page, "admin@demo.test");
  await page.goto("/login?next=%2F", { waitUntil: "domcontentloaded" });
  await expect(page).toHaveURL(/\/home\.html$/);
});