import { expect, test, type Page } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.setTimeout(60_000);

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es" },
});

async function signInAsDemoAdminAccount(page: Page): Promise<void> {
  await page.addInitScript(() => {
    localStorage.setItem("fv_locale", "es");
  });
  await page.route("**/api/club/i18n/context", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        userLocale: "es",
        clubDefaultLocale: "es",
        resolvedLocale: "es",
      }),
    });
  });
  const login = await page.request.post("/api/account/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok(), "POST /api/account/login").toBeTruthy();

  const meRes = await page.request.get("/api/account/me");
  expect(meRes.ok(), "GET /api/account/me").toBeTruthy();
  const me = (await meRes.json()) as {
    memberships?: Array<{ id: string; role?: string; status: string }>;
  };
  const adminMem = (me.memberships ?? []).find(
    (m) => m.status === "active" && m.role === "admin",
  );
  expect(adminMem, "active demo admin membership").toBeTruthy();

  const sw = await page.request.post("/api/account/switch-club", {
    data: { membershipId: adminMem!.id },
  });
  expect(sw.ok(), "POST /api/account/switch-club").toBeTruthy();
}

test.describe("kiosk account session and two-window admin sync", () => {
  test("signed-out user is redirected to login with safe next from kiosk routes", async ({
    page,
  }) => {
    await page.goto("/club-screen.html", { waitUntil: "load" });
    await expect(page).toHaveURL(/\/login\?/);
    expect(new URL(page.url()).searchParams.get("next")).toBe("/club-screen.html");

    await page.goto("/club/screen", { waitUntil: "load" });
    await expect(page).toHaveURL(/\/login\?/);
    expect(new URL(page.url()).searchParams.get("next")).toBe("/club-screen.html");

    await page.goto("/c/demo/screen", { waitUntil: "load" });
    await expect(page).toHaveURL(/\/login\?/);
    expect(new URL(page.url()).searchParams.get("next")).toBe("/c/demo/screen");
  });

  test("signed-in admin sees kiosk directly without activation form and opens it from Abrir pantalla del club link", async ({
    page,
  }) => {
    await signInAsDemoAdminAccount(page);
    await stubArcgisTiles(page);

    await page.goto("/club-admin-map.html", { waitUntil: "networkidle" });
    const openLink = page.locator("a[data-open-kiosk-link]");
    await expect(openLink).toBeVisible();
    await expect(openLink).toHaveText("Abrir pantalla del club");
    await expect(openLink).toHaveAttribute("target", "_blank");
    await expect(openLink).toHaveAttribute("rel", "noopener");
    await expect(openLink).toHaveAttribute("href", "/c/demo/screen");

    const popupPromise = page.waitForEvent("popup");
    await openLink.click();
    const screenPage = await popupPromise;
    await stubArcgisTiles(screenPage);
    await screenPage.waitForLoadState("networkidle");

    await expect(screenPage).toHaveURL(/\/c\/demo\/screen$/);
    await expect(screenPage.locator("#activate")).toHaveCount(0);
    await expect(screenPage.locator("#activate-token")).toHaveCount(0);
    await expect(screenPage.locator('[data-testid="kiosk-map"]')).toBeVisible({ timeout: 15_000 });
    await expect(screenPage.locator("#btn-local-qr")).toBeVisible({ timeout: 10_000 });
    await screenPage.close();
  });

  test("two pages in one browser context stay authenticated, sync admin changes immediately via channel, and log out cleanly with no loop", async ({
    context,
  }) => {
    test.setTimeout(process.env.CI ? 180_000 : 120_000);
    const adminPage = await context.newPage();
    await stubArcgisTiles(adminPage);
    await signInAsDemoAdminAccount(adminPage);

    const screenPage = await context.newPage();
    await screenPage.addInitScript(() => {
      localStorage.setItem("fv_locale", "es");
    });
    await stubArcgisTiles(screenPage);

    const screenErrors: string[] = [];
    screenPage.on("pageerror", (err) => screenErrors.push(String(err)));

    try {
      // 1. Open admin page and kiosk screen in two pages sharing one browser context.
      await adminPage.goto("/club-admin-map.html", { waitUntil: "networkidle" });
      await screenPage.goto("/club-screen.html", { waitUntil: "networkidle" });

      await expect(screenPage.locator("#activate")).toHaveCount(0);
      await expect(screenPage.locator('[data-testid="kiosk-map"]')).toBeVisible({ timeout: 15_000 });
      await expect(screenPage.locator("#btn-local-qr")).toBeVisible({ timeout: 10_000 });

      // Both stay authenticated across multiple navigations and reloads.
      await adminPage.reload({ waitUntil: "networkidle" });
      await expect(adminPage).toHaveURL(/\/club-admin-map\.html/);
      await adminPage.goto("/club-admin-types.html", { waitUntil: "networkidle" });
      await expect(adminPage).toHaveURL(/\/club-admin-types\.html/);

      await screenPage.reload({ waitUntil: "networkidle" });
      await expect(screenPage).toHaveURL(/\/club-screen\.html/);
      await expect(screenPage.locator('[data-testid="kiosk-map"]')).toBeVisible({ timeout: 15_000 });

      // 2. Live screen layout save -> screen refetches promptly (< 2s) via BroadcastChannel/storage.
      await adminPage.goto("/club-screen.html?layoutEdit=1", { waitUntil: "networkidle" });
      const layoutRefetchPromise = screenPage.waitForRequest(
        (req) => req.url().includes("/api/display/kiosk-layout") && !req.url().includes("/stream"),
        { timeout: 8_000 },
      );
      const handle = adminPage.locator("#qr-wrap .kiosk-qr-resize-handle");
      const hbox = (await handle.boundingBox())!;
      await adminPage.mouse.move(hbox.x + hbox.width / 2, hbox.y + hbox.height / 2);
      await adminPage.mouse.down();
      await adminPage.mouse.move(hbox.x + 20, hbox.y + 20, { steps: 3 });
      await adminPage.mouse.up();
      await layoutRefetchPromise;

      // Also verify tail filter save on admin map triggers prompt /api/display/map refetch on screen.
      await adminPage.goto("/club-admin-map.html", { waitUntil: "networkidle" });
      const mapRefetchPromise = screenPage.waitForRequest(
        (req) => req.url().includes("/api/display/map"),
        { timeout: 15_000 },
      );
      await adminPage.locator("#save").click();
      await expect(adminPage.locator("#tails-msg")).toHaveText("Selección guardada.", {
        timeout: 10_000,
      });
      await mapRefetchPromise;

      // 3. Logout in the admin window cleanly redirects the screen to /login?next=/club-screen.html with no error loop.
      let loginNavigations = 0;
      screenPage.on("framenavigated", (frame) => {
        if (frame === screenPage.mainFrame() && frame.url().includes("/login")) {
          loginNavigations += 1;
        }
      });

      const logoutBtn = adminPage.locator("#admin-header-logout");
      await expect(logoutBtn).toBeVisible();
      await logoutBtn.click();

      await expect(adminPage).toHaveURL(/\/login/, { timeout: 10_000 });
      await expect(screenPage).toHaveURL(/\/login\?next=%2Fclub-screen\.html/, {
        timeout: process.env.CI ? 90_000 : 45_000,
      });

      // Wait briefly to confirm no redirect/error loop occurs after reaching /login.
      await screenPage.waitForTimeout(800);
      expect(loginNavigations).toBe(1);
      expect(screenErrors).toEqual([]);
    } finally {
      await screenPage.close().catch(() => {});
      await adminPage.close().catch(() => {});
    }
  });
});
