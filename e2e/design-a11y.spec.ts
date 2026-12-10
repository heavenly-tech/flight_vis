import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";

test.use({ locale: "es-CL", extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" } });

const PAGES = [
  { path: "/login", name: "login" },
  { path: "/signup.html", name: "signup" },
  { path: "/app.html", name: "app" },
  { path: "/account-clubs.html", name: "account-clubs" },
];

for (const { path, name } of PAGES) {
  test(`axe: ${name} has no serious or critical violations`, async ({ page }, testInfo) => {
    await page.goto(path);
    await expect(page.locator("html")).toHaveClass(/fv-i18n-painted/, { timeout: 30_000 });
    const results = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    const serious = results.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    if (serious.length) {
      await testInfo.attach(`axe-${name}.json`, {
        body: JSON.stringify(serious, null, 2),
        contentType: "application/json",
      });
    }
    expect(serious, `a11y violations on ${path}`).toEqual([]);
  });
}