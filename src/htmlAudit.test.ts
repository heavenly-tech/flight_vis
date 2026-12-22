import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { JSDOM } from "jsdom";
import { describe, expect, it } from "vitest";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

const rootHtmlFiles = fs
  .readdirSync(root)
  .filter((name) => name.endsWith(".html"))
  .sort();

const HTML_AUDIT_TIMEOUT_MS = 20_000;

interface ParsedHtmlFile {
  html: string;
  doc: Document;
}

const parsedHtmlCache = new Map<string, ParsedHtmlFile>();

function getParsedHtml(file: string): ParsedHtmlFile {
  let cached = parsedHtmlCache.get(file);
  if (!cached) {
    const html = fs.readFileSync(path.join(root, file), "utf8");
    const dom = new JSDOM(html);
    cached = { html, doc: dom.window.document };
    parsedHtmlCache.set(file, cached);
  }
  return cached;
}

const EN_ONLY_ARIA_OR_ALT = [
  "Live club map",
  "Check-in QR",
  "QR preview",
  "Toggle language",
  "Altitude profile and trim",
  "flight_vis home",
  "Live and language",
  "qr",
];

describe("root HTML accessibility and shared styling audit", () => {
  it("every root HTML file declares an appropriate es-CL or en lang attribute", () => {
    expect(rootHtmlFiles.length).toBeGreaterThan(10);
    for (const file of rootHtmlFiles) {
      const { doc } = getParsedHtml(file);
      const lang = doc.documentElement.getAttribute("lang") ?? "";
      if (file === "e2e-live.html") {
        expect(lang.startsWith("en"), `${file} lang="${lang}"`).toBe(true);
      } else {
        expect(lang.startsWith("es-CL"), `${file} lang="${lang}"`).toBe(true);
      }
    }
  }, HTML_AUDIT_TIMEOUT_MS);

  it("every interactive form control in root HTML files has an associated label", () => {
    const unlabeled: string[] = [];
    for (const file of rootHtmlFiles) {
      const { doc } = getParsedHtml(file);
      const controls = doc.querySelectorAll("input, select, textarea");
      for (const el of controls) {
        const tag = el.tagName.toLowerCase();
        const type = (el.getAttribute("type") ?? "").toLowerCase();
        if (tag === "input" && ["hidden", "submit", "button", "reset", "image"].includes(type)) {
          continue;
        }
        if (el.getAttribute("aria-hidden") === "true") {
          continue;
        }
        const id = el.getAttribute("id");
        const hasForLabel = Boolean(id && doc.querySelector(`label[for="${id}"]`));
        const hasWrappingLabel = Boolean(el.closest("label"));
        const hasAriaLabel = Boolean(el.getAttribute("aria-label")?.trim());
        const hasAriaLabelledBy = Boolean(el.getAttribute("aria-labelledby")?.trim());
        const hasI18nAria = Boolean(el.getAttribute("data-i18n-aria")?.trim());
        if (!hasForLabel && !hasWrappingLabel && !hasAriaLabel && !hasAriaLabelledBy && !hasI18nAria) {
          unlabeled.push(`${file}: ${el.outerHTML}`);
        }
      }
    }
    expect(unlabeled).toEqual([]);
  }, HTML_AUDIT_TIMEOUT_MS);

  it("no root HTML file retains known English-only aria-label or alt literals", () => {
    const hits: string[] = [];
    for (const file of rootHtmlFiles) {
      const { doc } = getParsedHtml(file);
      for (const el of doc.querySelectorAll("[aria-label], [alt]")) {
        const aria = el.getAttribute("aria-label")?.trim();
        const alt = el.getAttribute("alt")?.trim();
        if (aria && EN_ONLY_ARIA_OR_ALT.includes(aria)) {
          hits.push(`${file}: aria-label="${aria}"`);
        }
        if (alt && EN_ONLY_ARIA_OR_ALT.includes(alt)) {
          hits.push(`${file}: alt="${alt}"`);
        }
      }
    }
    expect(hits).toEqual([]);
  }, HTML_AUDIT_TIMEOUT_MS);

  it("no root HTML file uses #ddd or #ccc light borders and user pages include the shared stylesheet", () => {
    const mainTs = fs.readFileSync(path.join(root, "src", "main.ts"), "utf8");
    const mainImportsStyle = mainTs.includes("./style.css");
    expect(mainImportsStyle).toBe(true);

    const lightBorders: string[] = [];
    const missingStyle: string[] = [];

    for (const file of rootHtmlFiles) {
      const { html } = getParsedHtml(file);
      if (/#(?:ddd|ccc)\b/i.test(html)) {
        lightBorders.push(file);
      }
      if (file === "e2e-live.html") continue;
      if (file === "index.html") {
        if (!html.includes("/src/main.ts") || !mainImportsStyle) {
          missingStyle.push(file);
        }
        continue;
      }
      if (file === "embed-3d.html") {
        const embedTs = fs.readFileSync(path.join(root, "src", "embed", "embed3d.ts"), "utf8");
        if (!html.includes("/src/embed/embed3d.ts") || !embedTs.includes("./embed3d.css")) {
          missingStyle.push(file);
        }
        continue;
      }
      if (!html.includes('href="/src/style.css"')) {
        missingStyle.push(file);
      }
    }

    expect(lightBorders).toEqual([]);
    expect(missingStyle).toEqual([]);
  });

  it("status and error elements declare live-region roles", () => {
    const statusSelectorsByFile: Record<string, string[]> = {
      "index.html": [
        "#status",
        "#live-status",
        "#globe-loading",
        "#globe-boot-error-msg",
        "#demo-banner",
        "#rename-warn",
        "#admin-qr-status",
      ],
      "login.html": ["#form-msg"],
      "login-legacy.html": ["#err", "#locked"],
      "signup.html": ["#msg"],
      "club-register.html": ["#msg"],
      "club-signup.html": ["#msg"],
      "account.html": ["#msg"],
      "account-clubs.html": ["#join-msg", "#clubs-msg"],
      "home.html": ["#home-join-msg", "#home-panel-status"],
      "app.html": ["#status"],
      "club-admin-map.html": ["#tails-msg", "#live-empty"],
      "club-admin-settings.html": [
        "#club-locale-msg",
        "#club-slug-msg",
        "#club-base-msg",
        "#club-trail-msg",
        "#club-nearby-public-msg",
        "#club-delete-msg",
      ],
      "club-admin-kiosk.html": ["#kiosk-checkin-visible-msg", "#status"],
      "club-admin-checkin-qr.html": ["#status"],
      "club-admin-pilots.html": ["#invite-status"],
      "club-screen.html": ["#status-bar"],
      "public-map.html": ["#empty-state", "#map-error"],
      "share-flight.html": ["#status"],
      "embed-3d.html": ["#status"],
    };

    const missingLive: string[] = [];
    for (const [file, selectors] of Object.entries(statusSelectorsByFile)) {
      const { doc } = getParsedHtml(file);
      for (const sel of selectors) {
        const el = doc.querySelector(sel);
        if (!el) {
          missingLive.push(`${file}: missing element ${sel}`);
          continue;
        }
        const role = el.getAttribute("role");
        const ariaLive = el.getAttribute("aria-live");
        const ok = role === "alert" || (role === "status" && ariaLive === "polite");
        if (!ok) {
          missingLive.push(`${file} ${sel}: role=${role} aria-live=${ariaLive}`);
        }
      }
    }
    expect(missingLive).toEqual([]);
  }, HTML_AUDIT_TIMEOUT_MS);

  it("club screen loads kiosk interaction stylesheet without inline visualization editor form", () => {
    const { doc } = getParsedHtml("club-screen.html");
    expect(doc.querySelector('link[href="/src/club/clubScreenKiosk.css"]')).not.toBeNull();
    expect(doc.querySelector('link[href="/src/club/clubScreenTv.css"]')).not.toBeNull();
    expect(doc.querySelector("#qr-x")).toBeNull();
  });

  it("shared stylesheet defines design tokens and page shell primitives", () => {
    const styleCss = fs.readFileSync(path.join(root, "src", "style.css"), "utf8");
    const sharedCss = fs.readFileSync(path.join(root, "src", "uiShared.css"), "utf8");
    const tokensCss = fs.readFileSync(path.join(root, "src", "design", "tokens.css"), "utf8");
    const componentsCss = fs.readFileSync(path.join(root, "src", "design", "components.css"), "utf8");
    expect(styleCss).toContain('@import "./uiShared.css"');
    expect(sharedCss).toContain("@import");
    expect(tokensCss).toContain("--fv-brand-navy");
    expect(tokensCss).toContain("--fv-brand-cyan");
    expect(componentsCss).toContain(".btn-primary");
    expect(componentsCss).toContain(".btn-secondary");
    expect(sharedCss).toContain(".visually-hidden");
    expect(sharedCss).toContain(".auth-card");
    expect(sharedCss).toContain(".field");
    expect(sharedCss).toContain(".lang-bar");
    const shellCss = fs.readFileSync(path.join(root, "src", "design", "shell.css"), "utf8");
    expect(shellCss).toContain(".fv-skip-link");
  });
});
