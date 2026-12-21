import { test, expect } from "@playwright/test";
import { installCspObservers, stubArcgisTiles } from "./globe-csp-helpers";

test("admin QR button hidden when logged out", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeVisible({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeHidden();

  await expect(page.locator("#btn-admin-qr")).toBeHidden();
  await expect(page.locator("#admin-qr-overlay")).toBeHidden();
  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("admin QR button visible for club admin", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await expect(page.locator("#btn-admin-qr")).toBeVisible({ timeout: 15_000 });

  await expect(page.locator("#admin-qr-overlay")).toBeHidden();
  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("admin QR overlay opens on button click", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await page.locator("#btn-admin-qr").click();

  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 5_000 });

  await expect(page.locator("#admin-qr-img")).toHaveAttribute("src", /\/api\/admin\/checkin-qr\.svg/, {
    timeout: 5_000,
  });

  await expect(page.locator("#admin-qr-status")).toBeVisible();

  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("admin QR overlay minimizes and restores", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await page.locator("#btn-admin-qr").click();
  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 5_000 });

  await page.locator("#admin-qr-minimize").click();

  await expect(page.locator("#admin-qr-overlay")).toBeHidden({ timeout: 2_000 });
  await expect(page.locator("#admin-qr-pill")).toBeVisible({ timeout: 2_000 });

  await page.locator("#admin-qr-pill").click();

  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 2_000 });
  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  await expect(page.locator("#admin-qr-img")).toHaveAttribute("src", /\/api\/admin\/checkin-qr\.svg/, {
    timeout: 5_000,
  });

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("admin QR overlay closes on button click", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await page.locator("#btn-admin-qr").click();
  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 5_000 });

  await page.locator("#btn-admin-qr").click();

  await expect(page.locator("#admin-qr-overlay")).toBeHidden({ timeout: 2_000 });
  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test("admin QR button hidden for non-admin logged-in pilot", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  const login = await page.request.post("/api/club/login", {
    data: { email: "pilot@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await expect(page.locator("#btn-admin-qr")).toBeHidden();
  await expect(page.locator("#admin-qr-overlay")).toBeHidden();
  await expect(page.locator("#admin-qr-pill")).toBeHidden();

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});

test.setTimeout(60_000);
test("admin QR overlay stays within viewport on drag and resize", async ({ page }) => {
  await stubArcgisTiles(page);
  const { consoleErrors, pageErrors } = installCspObservers(page);

  async function pointerDrag(selector: string, fromX: number, fromY: number, toX: number, toY: number) {
    await page.evaluate(({ selector, fromX, fromY, toX, toY }) => {
      const el = document.querySelector(selector)!;
      const opts = { bubbles: true, cancelable: true, pointerId: 1, pointerType: "mouse", isPrimary: true, button: 0, buttons: 1 };
      el.dispatchEvent(new PointerEvent("pointerdown", { ...opts, clientX: fromX, clientY: fromY }));
      window.dispatchEvent(new PointerEvent("pointermove", { ...opts, clientX: toX, clientY: toY }));
      window.dispatchEvent(new PointerEvent("pointerup", { ...opts, buttons: 0, clientX: toX, clientY: toY }));
    }, { selector, fromX, fromY, toX, toY });
  }

  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();

  await page.goto("/");
  await expect(page.locator("#btn-login")).toBeHidden({ timeout: 15_000 });
  await expect(page.locator("#btn-account")).toBeVisible({ timeout: 15_000 });

  await page.locator("#btn-admin-qr").click();
  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 5_000 });

  const overlay = page.locator("#admin-qr-overlay");
  const header = page.locator(".admin-qr-header");
  const resizeHandle = page.locator("#admin-qr-resize");

  const { vw, vh } = await page.evaluate(() => ({ vw: window.innerWidth, vh: window.innerHeight }));
  expect(vw).toBeGreaterThan(0);
  expect(vh).toBeGreaterThan(0);

  const headerBox1 = await header.boundingBox();
  expect(headerBox1).toBeDefined();
  const grabX1 = headerBox1!.x + 20;
  const grabY1 = headerBox1!.y + headerBox1!.height / 2;

  await pointerDrag(".admin-qr-header", grabX1, grabY1, grabX1 - 5000, grabY1 - 5000);

  const afterDrag1 = await overlay.boundingBox();
  expect(afterDrag1!.x).toBeGreaterThanOrEqual(0);
  expect(afterDrag1!.y).toBeGreaterThanOrEqual(0);

  const headerBox2 = await header.boundingBox();
  expect(headerBox2).toBeDefined();
  const grabX2 = headerBox2!.x + 20;
  const grabY2 = headerBox2!.y + headerBox2!.height / 2;

  await pointerDrag(".admin-qr-header", grabX2, grabY2, grabX2 + 5000, grabY2 + 5000);

  const afterDrag2 = await overlay.boundingBox();
  expect(afterDrag2!.x + afterDrag2!.width).toBeLessThanOrEqual(vw + 1);
  expect(afterDrag2!.y + afterDrag2!.height).toBeLessThanOrEqual(vh + 1);

  const headerBox3 = await header.boundingBox();
  expect(headerBox3).toBeDefined();
  const grabX3 = headerBox3!.x + 20;
  const grabY3 = headerBox3!.y + headerBox3!.height / 2;

  await pointerDrag(".admin-qr-header", grabX3, grabY3, grabX3 - 5000, grabY3 - 5000);

  const resizeBox = await resizeHandle.boundingBox();
  expect(resizeBox).toBeDefined();
  const resizeCenterX = resizeBox!.x + resizeBox!.width / 2;
  const resizeCenterY = resizeBox!.y + resizeBox!.height / 2;

  await pointerDrag("#admin-qr-resize", resizeCenterX, resizeCenterY, resizeCenterX + 5000, resizeCenterY + 5000);

  const afterResize = await overlay.boundingBox();
  expect(afterResize!.width).toBeLessThanOrEqual(vw + 1);
  expect(afterResize!.height).toBeLessThanOrEqual(vh + 1);
  expect(afterResize!.x + afterResize!.width).toBeLessThanOrEqual(vw + 1);
  expect(afterResize!.y + afterResize!.height).toBeLessThanOrEqual(vh + 1);
  expect(afterResize!.width).toBeGreaterThan(headerBox1!.width);

  await page.locator("#admin-qr-minimize").click();
  await expect(page.locator("#admin-qr-overlay")).toBeHidden({ timeout: 2_000 });
  await expect(page.locator("#admin-qr-pill")).toBeVisible({ timeout: 2_000 });

  await page.locator("#admin-qr-pill").click();
  await expect(page.locator("#admin-qr-overlay")).toBeVisible({ timeout: 2_000 });

  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
});
