import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

test.use({ locale: "es-CL", extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" } });

const PUBLIC_PAGES = [
  { path: "/login", name: "login" },
  { path: "/signup.html", name: "signup" },
  { path: "/app.html", name: "app" },
  { path: "/account-clubs.html", name: "account-clubs" },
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
    await assertNoSeriousAxeViolations(page, path, name, testInfo);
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