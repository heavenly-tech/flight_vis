import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { initI18n } from "../i18n/index";
import { bindAppShellMapChrome, mountAppShell, type AppShellState } from "./appShell";
import { CHROME_MOVE_HIDE_PX, CHROME_TOP_REVEAL_PX } from "./chromeAutoHide";

const root = path.dirname(path.dirname(path.dirname(fileURLToPath(import.meta.url))));

beforeAll(() => {
  if (typeof globalThis.PointerEvent === "undefined") {
    class TestPointerEvent extends MouseEvent {
      pointerId: number;
      pointerType: string;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 0;
        this.pointerType = init.pointerType ?? "mouse";
      }
    }
    globalThis.PointerEvent = TestPointerEvent as typeof PointerEvent;
  }
});

const shellState = (partial?: Partial<AppShellState>): AppShellState => ({
  email: "pilot@club.cl",
  initials: "PC",
  role: "admin",
  activeMembership: {
    id: "m1",
    status: "active",
    role: "admin",
    slug: "demo",
    name: "Demo",
  },
  memberships: [
    {
      id: "m1",
      status: "active",
      role: "admin",
      slug: "demo",
      name: "Demo",
    },
  ],
  auth: { authenticated: true, configured: true, canManageLibrary: true },
  pendingRequests: 0,
  ...partial,
});

describe("app shell page coverage", () => {
  it("mounts from the signed-in pages that gained the bar", () => {
    const sources = [
      "src/club/pilot.ts",
      "src/entrar/accountPage.ts",
      "src/entrar/misClubs.ts",
      "src/club/clubDisplayCore.ts",
      "src/club/flightLive.ts",
      "src/home/homePage.ts",
      "src/club/adminCommon.ts",
      "src/club/adminShell.ts",
    ];
    for (const rel of sources) {
      const src = fs.readFileSync(path.join(root, rel), "utf8");
      expect(src).toMatch(/mountAppShell|bootAppShell|loadAppShellState/);
    }
  });

  it("skips unattended kiosk display chrome", () => {
    const src = fs.readFileSync(path.join(root, "src/club/clubDisplayCore.ts"), "utf8");
    expect(src).toMatch(/if\s*\(\s*!unattendedKiosk\s*\)/);
    expect(src).toMatch(/bootAppShell\(\{\s*hideUpload:\s*true\s*\}\)/);
  });
});

describe("mountAppShell", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    document.body.className = "";
    vi.unstubAllGlobals();
  });

  it("renders shared top bar options and marks flights active on club-pilot", () => {
    initI18n({ stored: "es" });
    mountAppShell(shellState(), { activePath: "/club-pilot.html" });
    const header = document.getElementById("app-shell-header");
    expect(header?.querySelector(".app-shell-topbar")).not.toBeNull();
    expect(header?.textContent).toContain("Mapa en vivo");
    expect(header?.textContent).toContain("Mis vuelos");
    expect(header?.textContent).toContain("Administrar");
    expect(header?.textContent).toContain("Pantalla");
    expect(
      header?.querySelector('a[href="/club-pilot.html"]')?.classList.contains("is-active"),
    ).toBe(true);
  });

  it("can hide upload and show a context exit on crowded map pages", () => {
    initI18n({ stored: "es" });
    mountAppShell(shellState(), {
      activePath: "/club-flight.html",
      hideUpload: true,
      contextActions: [{ id: "exit-flight", label: "Salir del vuelo", href: "/club-pilot.html" }],
    });
    const header = document.getElementById("app-shell-header");
    expect(header?.querySelector(".app-shell-upload-desktop")).toBeNull();
    expect(header?.querySelector('[data-shell-action="exit-flight"]')?.textContent).toBe(
      "Salir del vuelo",
    );
  });
});

describe("bindAppShellMapChrome", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    document.body.className = "";
  });

  it("hides the shell on map drag and reveals it on top-edge hover", () => {
    initI18n({ stored: "es" });
    const map = document.createElement("div");
    document.body.append(map);
    const unbind = bindAppShellMapChrome(map);

    map.dispatchEvent(
      new PointerEvent("pointerdown", {
        bubbles: true,
        pointerId: 1,
        clientX: 80,
        clientY: 120,
        button: 0,
      }),
    );
    window.dispatchEvent(
      new PointerEvent("pointermove", {
        bubbles: true,
        pointerId: 1,
        clientX: 80 + CHROME_MOVE_HIDE_PX + 5,
        clientY: 140,
      }),
    );
    expect(document.body.classList.contains("app-shell-chrome-hidden")).toBe(true);

    window.dispatchEvent(
      new MouseEvent("mousemove", { bubbles: true, clientX: 12, clientY: 10 }),
    );
    expect(document.body.classList.contains("app-shell-chrome-hidden")).toBe(false);
    expect(CHROME_TOP_REVEAL_PX).toBeGreaterThan(0);

    unbind();
  });
});
