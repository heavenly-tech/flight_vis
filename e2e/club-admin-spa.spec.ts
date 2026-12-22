import { expect, test } from "@playwright/test";

async function loginAdmin(page: import("@playwright/test").Page): Promise<void> {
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
}

test("club admin spa switches tabs without full reload and honors popstate", async ({ page }) => {
  await loginAdmin(page);

  const clubMeUrls: string[] = [];
  const pendingUrls: string[] = [];
  page.on("request", (req) => {
    const u = req.url();
    if (u.includes("/api/club/me") && req.method() === "GET") clubMeUrls.push(u);
    if (u.includes("/api/admin/pending-counts")) pendingUrls.push(u);
  });

  let documentRequests = 0;
  page.on("request", (req) => {
    if (req.resourceType() === "document" && req.url().includes("club-admin-")) {
      documentRequests += 1;
    }
  });

  await page.goto("/club-admin-types.html", { waitUntil: "networkidle" });
  await expect(page.locator("nav.admin-nav")).toBeVisible({ timeout: 20_000 });
  await expect(page.locator("#code")).toBeVisible();

  const meAfterBoot = clubMeUrls.length;
  const pendingAfterBoot = pendingUrls.length;
  expect(meAfterBoot).toBeLessThanOrEqual(2);
  expect(pendingAfterBoot).toBeLessThanOrEqual(2);

  const beforeDocs = documentRequests;
  await page.locator('nav.admin-nav a[href="/club-admin-tails.html"]').click();
  await expect(page).toHaveURL(/\/club-admin-tails\.html/);
  await expect(page.locator("#tail-input")).toBeVisible({ timeout: 15_000 });
  expect(documentRequests).toBe(beforeDocs);

  await page.goBack();
  await expect(page).toHaveURL(/\/club-admin-types\.html/);
  await expect(page.locator("#code")).toBeVisible({ timeout: 15_000 });
  expect(documentRequests).toBe(beforeDocs);
});

test("club-admin-kiosk-layout.html redirects to club-screen layout editor", async ({ page }) => {
  await loginAdmin(page);
  await page.goto("/club-admin-kiosk-layout.html", { waitUntil: "domcontentloaded" });
  await page.waitForURL(/\/club-screen\.html\?layoutEdit=1/, { timeout: 20_000 });
});

test("direct club-admin HTML routes remain bookmarkable after login", async ({ page }) => {
  await loginAdmin(page);
  for (const path of [
    "/club-admin-types.html",
    "/club-admin-pilots.html",
    "/club-admin-map.html",
    "/club-admin-settings.html",
    "/club-admin-kiosk.html",
  ]) {
    const res = await page.goto(path, { waitUntil: "domcontentloaded" });
    expect(res?.ok(), path).toBeTruthy();
    await expect(page).toHaveURL(new RegExp(path.replace(".", "\\.")));
    await expect(page.locator("nav.admin-nav")).toBeVisible({ timeout: 20_000 });
  }
});
