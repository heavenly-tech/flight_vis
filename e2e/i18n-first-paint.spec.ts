import { expect, test } from "@playwright/test";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({
  locale: "es-CL",
  extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" },
});

const ENGLISH_LOGIN_SNIPPETS = [
  /sign in/i,
  /send sign-in link/i,
  /use your email and password/i,
  /^log in$/i,
];

test("login first paint is Spanish when locale is es", async ({ page }) => {
  await page.goto("/login", { waitUntil: "domcontentloaded" });
  await expect(page.locator("html")).toHaveClass(/\bjs\b/, { timeout: 5_000 });
  await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 5_000 });

  const h1 = await page.locator("h1").innerText();
  expect(h1).toMatch(/iniciar sesión/i);

  const lead = await page.locator("#login-lead").innerText();
  expect(lead).toMatch(/correo|contraseña|enlace/i);
  for (const re of ENGLISH_LOGIN_SNIPPETS) {
    expect(lead).not.toMatch(re);
  }
});

test("globe home shell text is Spanish before viewer modules finish loading", async ({ page }) => {
  await stubArcgisTiles(page);
  await page.goto("/vuelo-5", { waitUntil: "domcontentloaded" });
  await expect(page.locator("html")).toHaveClass(/\bjs\b/, { timeout: 5_000 });
  await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 5_000 });

  const loginChip = page.locator("#btn-login");
  await expect(loginChip).toHaveText(/iniciar sesión/i);
  await expect(loginChip).not.toHaveText(/^log in$/i);

  const flightName = await page.locator("#flight-name").innerText();
  expect(flightName).not.toMatch(/^loading/i);
  expect(flightName).toMatch(/cargando/i);
});