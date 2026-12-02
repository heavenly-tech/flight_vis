import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});

test("legacy kiosk layout admin URL redirects to live club screen visualization edit", async ({ page }) => {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
  await stubArcgisTiles(page);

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

  await page.goto("/club-admin-kiosk-layout.html", { waitUntil: "networkidle" });
  await expect(page).toHaveURL(/\/club-screen\.html\?layoutEdit=1/);
  await expect(page.locator("#btn-edit-visualization")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#qr-wrap")).toBeVisible({ timeout: 10_000 });
  await expect(page.locator(".kiosk-qr-resize-handle")).toBeVisible();
});