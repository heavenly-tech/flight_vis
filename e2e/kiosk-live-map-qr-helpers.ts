import fs from "node:fs";
import path from "node:path";
import { expect } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

export const KIOSK_ARTIFACT_DIR =
  process.env.FV_KIOSK_ARTIFACT_DIR ||
  (fs.existsSync("/opt/cursor/artifacts") ? "/opt/cursor/artifacts" : "");

export async function saveKioskArtifactShot(
  page: import("@playwright/test").Page,
  filename: string,
): Promise<void> {
  if (!KIOSK_ARTIFACT_DIR) return;
  fs.mkdirSync(KIOSK_ARTIFACT_DIR, { recursive: true });
  await page.screenshot({
    path: path.join(KIOSK_ARTIFACT_DIR, filename),
    fullPage: false,
  });
}

export async function stubKioskDisplayApis(page: import("@playwright/test").Page) {
  await page.route("**/api/club/screen/qr.svg*", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "image/svg+xml",
      body: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#fff"/><path d="M1 1h3v3H1zm5 0h3v3H6z" fill="#111"/></svg>`,
    });
  });
}

export async function loginDemoAdmin(page: import("@playwright/test").Page) {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
}

export async function stubKioskMapAndBase(
  page: import("@playwright/test").Page,
  aircraft: unknown[] = [],
) {
  await stubArcgisTiles(page);
  await stubKioskDisplayApis(page);
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ aircraft }),
    });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Club demo" }),
    });
  });
}