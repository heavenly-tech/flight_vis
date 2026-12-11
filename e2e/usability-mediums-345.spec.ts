import { expect, test } from "@playwright/test";
import { hooksUrl, stubArcgisTiles } from "./globe-csp-helpers";

test.use({ locale: "es-CL", extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" } });

test("globe HUD, ARIA, and document lang localize in es-CL and switch to en", async ({ page }) => {
  await stubArcgisTiles(page);
  const miniGpx = `<?xml version="1.0" encoding="UTF-8"?>
<gpx xmlns="http://www.topografix.com/GPX/1/1" version="1.1">
  <trk><name>Vuelo 5</name><trkseg>
    <trkpt lat="-33.4000" lon="-70.6000"><time>2024-06-01T12:00:00Z</time><ele>1200</ele></trkpt>
    <trkpt lat="-33.4100" lon="-70.6100"><time>2024-06-01T12:01:00Z</time><ele>1250</ele></trkpt>
    <trkpt lat="-33.4200" lon="-70.6200"><time>2024-06-01T12:02:00Z</time><ele>1300</ele></trkpt>
  </trkseg></trk>
</gpx>`;
  await page.route("**/api/flights/vuelo-5", (route) => {
    if (route.request().method() !== "GET") return route.continue();
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        slug: "vuelo-5",
        name: "Vuelo 5",
        fileName: "vuelo5.gpx",
        trimStartMs: null,
        trimEndMs: null,
        tags: [],
        track: miniGpx,
        updatedAt: "2026-06-01T12:00:00.000Z",
      }),
    });
  });
  await page.goto(hooksUrl("/vuelo-5"));

  await expect(page.locator("#flight-name")).not.toHaveText(/Loading|Cargando/, { timeout: 60_000 });
  await expect(page.locator("#hud")).toBeVisible({ timeout: 60_000 });

  expect(await page.evaluate(() => document.documentElement.lang)).toBe("es-CL");
  await expect(page.locator('[data-i18n="globe.hudSpeed"]')).toHaveText("VEL");
  await expect(page.locator('[data-i18n="globe.hudTime"]')).toHaveText("TIEMPO");
  await expect(page.locator("#summary")).toContainText("máx.");
  await expect(page.locator(".brand-lockup")).toHaveAttribute("aria-label", "Inicio de flight_vis");
  await expect(page.locator("#profile")).toHaveAttribute(
    "aria-label",
    "Perfil de altitud y recorte",
  );

  await page.locator("#btn-more").click();
  await page.locator("#btn-lang").click();

  await expect.poll(() => page.evaluate(() => document.documentElement.lang)).toBe("en");
  await expect(page.locator('[data-i18n="globe.hudSpeed"]')).toHaveText("SPD");
  await expect(page.locator('[data-i18n="globe.hudTime"]')).toHaveText("TIME");
  await expect(page.locator("#summary")).toContainText("max");
  await expect(page.locator(".brand-lockup")).toHaveAttribute("aria-label", "flight_vis home");
  await expect(page.locator("#profile")).toHaveAttribute("aria-label", "Altitude profile and trim");
});

test("auth and signup pages share dark card styling, explicit labels, and clean login lang spacing", async ({
  page,
}) => {
  await page.goto("/login", { waitUntil: "domcontentloaded" });
  const langBox = (await page.locator("#lang-slot").boundingBox())!;
  const h1Box = (await page.locator("h1").boundingBox())!;
  expect(langBox).not.toBeNull();
  expect(h1Box).not.toBeNull();
  expect(h1Box.y).toBeGreaterThanOrEqual(langBox.y + langBox.height + 6);

  for (const route of ["/signup", "/c/demo/registro", "/club-signup.html"]) {
    await page.goto(route, { waitUntil: "domcontentloaded" });
    await expect(page.locator("main.auth-card")).toBeVisible({ timeout: 15_000 });
    const bg = await page
      .locator("main.auth-card")
      .evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(bg).toBe("rgb(16, 21, 29)");

    const linkColor = await page
      .locator("main a")
      .first()
      .evaluate((el) => getComputedStyle(el).color);
    expect(linkColor).toBe("rgb(103, 232, 249)");

    const unlabeledCount = await page.evaluate(() => {
      const els = [...document.querySelectorAll("input, select, textarea")];
      return els.filter((el) => {
        const t = (el.getAttribute("type") ?? "").toLowerCase();
        if (["hidden", "submit", "button"].includes(t)) return false;
        if (el.getAttribute("aria-hidden") === "true") return false;
        const id = el.getAttribute("id");
        const hasFor = Boolean(id && document.querySelector(`label[for="${id}"]`));
        return !hasFor && !el.closest("label") && !el.getAttribute("aria-label");
      }).length;
    });
    expect(unlabeledCount, `unlabeled controls on ${route}`).toBe(0);
  }
});

test("live club screen auto-saves QR layout drag on the kiosk map", async ({ page }) => {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
  await stubArcgisTiles(page);

  let storedLayout = { x: 0.76, y: 0.76, size: 0.22, rev: 1, checkinQrVisible: true };
  let patchCalls = 0;

  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(storedLayout),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    if (route.request().method() === "PATCH") {
      patchCalls += 1;
      const body = route.request().postDataJSON() as { x: number; y: number; size: number };
      storedLayout = { ...storedLayout, ...body, rev: storedLayout.rev + 1 };
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(storedLayout),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(storedLayout),
    });
  });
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

  await page.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
  const handle = page.locator("#qr-wrap .kiosk-qr-resize-handle");
  await expect(handle).toBeVisible();
  const box = (await handle.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + 35, box.y + 35, { steps: 4 });
  await page.mouse.up();

  await expect.poll(() => patchCalls, { timeout: 8_000 }).toBeGreaterThan(0);
  expect(storedLayout.size).toBeGreaterThan(0.22 - 0.001);
});

test("admin map interpolates club slug in language help without double braces", async ({ page }) => {
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await stubArcgisTiles(page);
  await page.goto("/club-admin-map.html", { waitUntil: "networkidle" });
  const helpText = await page.locator("#club-locale-help").textContent();
  expect(helpText).toContain("/c/demo");
  expect(helpText).not.toContain("{{");
  expect(helpText).not.toContain("{slug}");
});
