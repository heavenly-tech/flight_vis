import { expect, test, type Page } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { stubArcgisTiles } from "./globe-csp-helpers";

const artifactDir = process.env.FV_HOME_ARTIFACT_DIR ?? "/opt/cursor/artifacts";

const pilotMe = {
  account: { id: "acc-artifact-pilot", email: "pilot@demo.test" },
  activeMembershipId: "mem-pilot",
  memberships: [
    { id: "mem-pilot", name: "Club Demo", slug: "club-demo", status: "active", role: "pilot" },
  ],
};

const adminMe = {
  account: { id: "acc-artifact-admin", email: "admin@demo.test" },
  activeMembershipId: "mem-admin",
  memberships: [
    { id: "mem-admin", name: "Club Demo", slug: "club-demo", status: "active", role: "admin" },
  ],
};

const noClubMe = {
  account: { id: "acc-artifact-solo", email: "solo@demo.test" },
  activeMembershipId: null,
  memberships: [],
};

const pendingMe = {
  account: { id: "acc-artifact-pend", email: "pending@demo.test" },
  activeMembershipId: "mem-pend",
  memberships: [
    { id: "mem-pend", name: "Club Demo", slug: "club-demo", status: "pending", role: "pilot" },
  ],
};

async function stubHome(page: Page, me: typeof pilotMe, adminPending = 0): Promise<void> {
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
      body: JSON.stringify({ pilots: 0, accessRequests: adminPending }),
    });
  });
  await page.route("**/api/club/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        clubName: "Club Demo",
        base: { icao: "DEMO", lat: -33.4, lon: -70.6 },
        aircraft: [{ tail: "D-EMA", pilotName: "Piloto Demo", lat: -33.41, lon: -70.61 }],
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
      ]),
    });
  });
}

test.describe("home screenshot artifacts", () => {
  test.skip(() => !process.env.FV_HOME_ARTIFACTS, "set FV_HOME_ARTIFACTS=1 to capture");

  test.beforeAll(() => {
    fs.mkdirSync(artifactDir, { recursive: true });
  });

  test("capture desktop pilot, admin, phone pilot/pending, biblioteca chip", async ({ page }) => {
    await stubArcgisTiles(page);

    await stubHome(page, pilotMe);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto("/home.html", { waitUntil: "domcontentloaded" });
    await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/);
    await page.screenshot({ path: path.join(artifactDir, "home-desktop-pilot.png"), fullPage: true });

    await stubHome(page, adminMe, 2);
    await page.goto("/home.html", { waitUntil: "domcontentloaded" });
    await expect(page.locator("#home-admin-attention")).toBeVisible();
    await page.screenshot({ path: path.join(artifactDir, "home-desktop-admin.png"), fullPage: true });

    await stubHome(page, pilotMe);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto("/home.html", { waitUntil: "domcontentloaded" });
    await page.screenshot({ path: path.join(artifactDir, "home-phone-pilot.png"), fullPage: true });

    await stubHome(page, pendingMe);
    await page.goto("/home.html", { waitUntil: "domcontentloaded" });
    await expect(page.locator("#home-empty-pending")).toBeVisible();
    await page.screenshot({ path: path.join(artifactDir, "home-phone-pending.png"), fullPage: true });

    await stubHome(page, pilotMe);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto("/home.html", { waitUntil: "domcontentloaded" });
    await page.locator('.home-mode-btn[data-mode="library"]').click();
    const toggle = page.locator("#home-demo-toggle");
    await expect(toggle).toHaveAttribute("aria-pressed", "true");
    await page.screenshot({ path: path.join(artifactDir, "home-biblioteca-demo-on.png"), fullPage: true });
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-pressed", "false");
    await page.screenshot({ path: path.join(artifactDir, "home-biblioteca-demo-off.png"), fullPage: true });
  });
});