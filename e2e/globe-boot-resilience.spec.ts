import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

async function mockSignedInApis(page: import("@playwright/test").Page): Promise<void> {
  await page.route("**/api/auth/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        authenticated: true,
        configured: true,
        canManageLibrary: true,
        legacyAuthenticated: false,
      }),
    });
  });
  await page.route("**/api/account/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        account: { email: "pilot@demo.test" },
        memberships: [],
      }),
    });
  });
  await page.route("**/api/club/me", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ pilot: null }),
    });
  });
}

test.describe.configure({ timeout: 120_000 });

test("auth hides #btn-login before Cesium finishes initializing", async ({ page }) => {
  await mockSignedInApis(page);
  await stubArcgisTiles(page);

  let releaseViewer: (() => void) | null = null;
  const viewerGate = new Promise<void>((resolve) => {
    releaseViewer = resolve;
  });

  await page.route("**/assets/**", async (route) => {
    const url = route.request().url();
    if (/viewer|cesium|Cesium/i.test(url) && /\.js(\?|$)/.test(url)) {
      await viewerGate;
    }
    await route.continue();
  });

  const goto = page.goto("/", { waitUntil: "domcontentloaded", timeout: 60_000 });
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 20_000 });
  await expect(page.locator("body")).toHaveClass(/globe-loading/);
  releaseViewer?.();
  await goto;
});

test("boot failure clears the loading overlay and shows Reload", async ({ page }) => {
  await page.addInitScript(() => {
    window.__fvGlobeLoadingWatchdogMs = 60_000;
  });
  await mockSignedInApis(page);

  await page.route("**/assets/**", async (route) => {
    const url = route.request().url();
    if (/viewer|cesium|Cesium/i.test(url) && /\.js(\?|$)/.test(url)) {
      await route.abort("failed");
      return;
    }
    await route.continue();
  });
  await page.route(/cesium/i, async (route) => {
    await route.abort("failed");
  });

  await page.goto("/", { waitUntil: "domcontentloaded", timeout: 60_000 });
  await expect(page.locator("#btn-globe-reload")).toBeVisible({ timeout: 30_000 });
  await expect(page.locator("#globe-boot-error-msg")).toBeVisible();
  await expect(page.locator("#globe-loading")).toBeHidden();
  await expect(page.locator("body")).not.toHaveClass(/globe-loading/);
  const reloadLabel = (await page.locator("#btn-globe-reload").textContent())?.trim() ?? "";
  expect(/^(Reload|Recargar)$/.test(reloadLabel)).toBe(true);
});

test("loading watchdog shows Reload when boot stalls", async ({ page }) => {
  await page.addInitScript(() => {
    window.__fvGlobeLoadingWatchdogMs = 800;
  });
  await mockSignedInApis(page);
  await stubArcgisTiles(page);

  await page.route("**/assets/**", async (route) => {
    const url = route.request().url();
    if (/viewer|cesium|Cesium/i.test(url) && /\.js(\?|$)/.test(url)) {
      await new Promise(() => undefined);
      return;
    }
    await route.continue();
  });

  await page.goto("/", { waitUntil: "domcontentloaded", timeout: 60_000 });
  await expect(page.locator("#btn-globe-reload")).toBeVisible({ timeout: 15_000 });
  await expect(page.locator("#globe-boot-error-msg")).toContainText(
    /taking too long|tardando demasiado/i,
  );
  await expect(page.locator("#globe-loading")).toBeHidden();
});
