import { expect, test } from "@playwright/test";

test("unauthenticated club admin redirects to unified login with next", async ({ page }) => {
  await page.goto("/club-admin-types.html", { waitUntil: "load" });
  await expect(page).toHaveURL(/\/login\?/);
  expect(new URL(page.url()).searchParams.get("next")).toBe("/club-admin-types.html");
});

test("club login honours safe next when session already exists", async ({ page }) => {
  const login = await page.request.post("/api/account/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
  const me = await page.request.get("/api/account/me");
  expect(me.ok()).toBeTruthy();
  const body = await me.json();
  const adminMem = (body.memberships as Array<{ id: string; role?: string; status: string }>).find(
    (m) => m.status === "active" && m.role === "admin",
  );
  expect(adminMem).toBeTruthy();
  const sw = await page.request.post("/api/account/switch-club", {
    data: { membershipId: adminMem!.id },
  });
  expect(sw.ok()).toBeTruthy();
  await page.goto("/login?next=/club-admin-kiosk-layout.html", { waitUntil: "load" });
  await page.waitForURL(/\/club-screen\.html\?layoutEdit=1/, { timeout: 20_000 });
});

test("password login honours safe next after sign-in", async ({ page }) => {
  await page.goto("/login?mode=password&next=/club-admin-kiosk-layout.html", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#submit-password")).toBeVisible();
  await page.locator("#login-form input[name=email]").fill("admin@demo.test");
  await page.locator("#login-form input[name=password]").fill("password12");
  await Promise.all([
    page.waitForResponse(
      (res) =>
        res.url().includes("/api/account/login") &&
        res.request().method() === "POST" &&
        res.status() === 303,
      { timeout: 45_000 },
    ),
    page.locator("#submit-password").click(),
  ]);
  await page.waitForURL(/\/club-screen\.html\?layoutEdit=1/, { timeout: 45_000 });
});