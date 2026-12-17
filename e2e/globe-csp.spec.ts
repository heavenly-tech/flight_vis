import { expect, test } from "@playwright/test";
import {
  assertGlobeRenders,
  hooksUrl,
  installCspObservers,
  mockAuthAuthenticated,
  mockLiveFixes,
  stubArcgisTiles,
} from "./globe-csp-helpers";

const LIVE_FIXES = [
  { t: 1_700_000_000_000, lat: -33.4, lon: -70.6, alt: 1200, alt_ref: "wgs84_ellipsoid" },
  { t: 1_700_000_001_000, lat: -33.41, lon: -70.61, alt: 1210, alt_ref: "wgs84_ellipsoid" },
];

test.describe("production CSP globe", () => {
  test.describe.configure({ mode: "serial" });
  test.setTimeout(120_000);

  test.beforeEach(async ({ page }) => {
    await stubArcgisTiles(page);
  });

  test("root shows the home globe under prod CSP", async ({ page }) => {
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
    const { consoleErrors, pageErrors } = installCspObservers(page);
    await page.goto(hooksUrl("/"));
    // Bare / polls nearby public flights and falls back to the demo sample.
    // The empty state is only for a slug that does not resolve.
    await expect(page.locator("#globe-empty")).toBeHidden();
    await expect(page.locator("#demo-banner")).toBeVisible({ timeout: 90_000 });
    await expect(page.locator("#flight-name")).not.toHaveText(/Loading|Cargando/, {
      timeout: 90_000,
    });
    await assertGlobeRenders(page, consoleErrors, pageErrors);
  });

  test("missing slug shows empty globe state under prod CSP", async ({ page }) => {
    const { consoleErrors, pageErrors } = installCspObservers(page);
    await page.goto(hooksUrl("/no-such-flight-csp"));
    await expect(page.locator("#globe-empty")).toBeVisible({ timeout: 90_000 });
    await expect(page.locator("#flight-name")).toHaveText(/Flight not found|Vuelo no encontrado/, {
      timeout: 90_000,
    });
    expect(consoleErrors.filter((e) => /Content Security Policy/i.test(e))).toEqual([]);
    expect(pageErrors).toEqual([]);
  });

  test("slug map /vuelo-5 under prod CSP", async ({ page }) => {
    const { consoleErrors, pageErrors } = installCspObservers(page);
    await page.goto(hooksUrl("/vuelo-5"));
    await assertGlobeRenders(page, consoleErrors, pageErrors);
  });

  test("live map /live/sess-csp under prod CSP", async ({ page }) => {
    await mockAuthAuthenticated(page);
    await mockLiveFixes(page, "sess-csp", LIVE_FIXES);

    const { consoleErrors, pageErrors } = installCspObservers(page);
    await page.goto(hooksUrl("/live/sess-csp"));
    await expect(page.locator("#flight-name")).toHaveText(/Live session|Sesión en vivo/, {
      timeout: 15_000,
    });
    await assertGlobeRenders(page, consoleErrors, pageErrors);
  });

  test("playback advances aircraft entity under prod CSP", async ({ page }) => {
    const { consoleErrors, pageErrors } = installCspObservers(page);
    await page.goto(hooksUrl("/vuelo-5"));
    await assertGlobeRenders(page, consoleErrors, pageErrors);

    const start = await page.evaluate(() => {
      const pos = window.__fvE2e?.getAircraftPosition();
      if (!pos) throw new Error("missing aircraft position before play");
      return pos;
    });

    await page.locator("#btn-play").click();
    await page.waitForFunction(
      (origin) => {
        const pos = window.__fvE2e?.getAircraftPosition();
        if (!pos) return false;
        return Math.hypot(pos.lon - origin.lon, pos.lat - origin.lat) > 1e-6;
      },
      start,
      { timeout: 60_000 },
    );

    expect(pageErrors.filter((e) => /EvalError/i.test(e))).toEqual([]);
    expect(consoleErrors).toEqual([]);
  });
});