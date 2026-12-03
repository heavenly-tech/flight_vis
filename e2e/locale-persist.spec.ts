import { test, expect } from "@playwright/test";
import { assertNoPasswordInUrl } from "./club-login-helpers";

/** Seeded by seed_demo_if_empty. Locale writes stay off admin@demo.test. */
const LOCALE_PILOT_EMAIL = "locale-persist@demo.test";

test.describe.configure({ mode: "serial" });

async function loginPilotViaClubApi(
  page: import("@playwright/test").Page,
  email: string,
): Promise<void> {
  const res = await page.request.post("/api/club/login", {
    headers: {
      "Content-Type": "application/x-www-form-urlencoded",
      "sec-fetch-site": "same-origin",
    },
    form: {
      email,
      password: "password12",
      next: "/club-pilot.html",
    },
    maxRedirects: 0,
    failOnStatusCode: false,
  });
  expect(res.status()).toBe(303);
  const loc = res.headers().location ?? "";
  assertNoPasswordInUrl(loc);
  await page.goto("/club-pilot.html", { waitUntil: "domcontentloaded" });
}

test("club pilot session loads profile after API login", async ({ page }) => {
  await loginPilotViaClubApi(page, LOCALE_PILOT_EMAIL);
  await expect(page).toHaveURL(/club-pilot\.html/);
  const me = await page.request.get("/api/club/i18n/context");
  expect(me.ok()).toBeTruthy();
  const json = (await me.json()) as { resolvedLocale?: string };
  expect(json.resolvedLocale).toBe("es");
});

test("logged-in pilot locale persists across reload", async ({ page }) => {
  await loginPilotViaClubApi(page, LOCALE_PILOT_EMAIL);
  try {
    const patch = await page.request.patch("/api/club/me/locale", {
      data: { locale: "en" },
    });
    expect(patch.ok()).toBeTruthy();
    await page.reload({ waitUntil: "domcontentloaded" });
    const ctx1 = await page.request.get("/api/club/i18n/context");
    expect((await ctx1.json() as { userLocale?: string }).userLocale).toBe("en");
    await page.reload({ waitUntil: "domcontentloaded" });
    const ctx2 = await page.request.get("/api/club/i18n/context");
    expect((await ctx2.json() as { userLocale?: string }).userLocale).toBe("en");
  } finally {
    // Saved locale beats Accept-Language. Put es back so a rerun of the
    // session test still resolves Spanish, even if this test fails midway.
    await page.request
      .patch("/api/club/me/locale", { data: { locale: "es" } })
      .catch(() => {});
  }
});