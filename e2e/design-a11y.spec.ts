import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { stubArcgisTiles } from "./globe-csp-helpers";

test.use({ locale: "es-CL", extraHTTPHeaders: { "Accept-Language": "es-CL,es;q=0.9" } });

const PAGES = [
  { path: "/login", name: "login" },
  { path: "/signup.html", name: "signup" },
  { path: "/app.html", name: "app" },
  { path: "/account-clubs.html", name: "account-clubs" },
  { path: "/", name: "globe-home" },
  { path: "/live/sess-a11y", name: "globe-live" },
];

for (const { path, name } of PAGES) {
  test(`axe: ${name} has no serious or critical violations`, async ({ page }, testInfo) => {
    if (name.startsWith("globe")) {
      await stubArcgisTiles(page);
      if (name === "globe-live") {
        await page.addInitScript(() => {
          class MockEventSource {
            readyState = 1;
            url: string;
            private listeners = new Map<string, Array<(ev: MessageEvent) => void>>();
            constructor(url: string) {
              this.url = url;
            }
            addEventListener(type: string, fn: (ev: MessageEvent) => void): void {
              const list = this.listeners.get(type) ?? [];
              list.push(fn);
              this.listeners.set(type, list);
            }
            close(): void {}
          }
          globalThis.EventSource = MockEventSource as typeof EventSource;
          const auth = { authenticated: true, configured: true, canManageLibrary: true };
          const origFetch = globalThis.fetch.bind(globalThis);
          globalThis.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
            const url = String(input);
            if (url.includes("/api/live/sess-a11y/fixes")) {
              return new Response(JSON.stringify({ fixes: [] }), { status: 200 });
            }
            if (url.includes("/api/auth/me")) {
              return new Response(JSON.stringify(auth), { status: 200 });
            }
            return origFetch(input, init);
          };
        });
      }
    }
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