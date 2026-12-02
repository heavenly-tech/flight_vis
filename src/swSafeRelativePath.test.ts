import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { describe, expect, it } from "vitest";

const root = dirname(fileURLToPath(import.meta.url));
const swPathJs = join(root, "../public/sw-safe-path.js");

function loadSwSafePath() {
  const code = readFileSync(swPathJs, "utf8");
  const sandbox: {
    safeRelativePath?: (raw: unknown) => string;
    sameOriginHref?: (path: string, origin: string) => string;
  } = {};
  vm.runInNewContext(
    `${code}\nsandbox.safeRelativePath = safeRelativePath;\nsandbox.sameOriginHref = sameOriginHref;`,
    { sandbox, URL: globalThis.URL },
  );
  return {
    safeRelativePath: sandbox.safeRelativePath!,
    sameOriginHref: sandbox.sameOriginHref!,
  };
}

describe("service worker safe notification URLs", () => {
  const origin = "https://flight.heavenly.cl";
  const { safeRelativePath, sameOriginHref } = loadSwSafePath();

  it("rejects backslash paths that escape the origin", () => {
    expect(safeRelativePath("/\\evil.com")).toBe("/");
    const resolved = new URL(safeRelativePath("/\\evil.com"), origin);
    expect(resolved.origin).toBe(origin);
    expect(resolved.pathname).toBe("/");

    const href = sameOriginHref("/\\evil.com", origin);
    expect(new URL(href).origin).toBe(origin);
    expect(href).toBe(`${origin}/club-admin-map.html`);
  });

  it("allows same-origin relative paths", () => {
    expect(sameOriginHref("/club-admin-map.html", origin)).toBe(
      `${origin}/club-admin-map.html`,
    );
  });

  it("rejects protocol-relative paths", () => {
    expect(safeRelativePath("//evil.com/x")).toBe("/");
  });
});