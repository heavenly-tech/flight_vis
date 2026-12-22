import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { initI18n } from "../i18n/index";
import { resetAdminNavStateForTests } from "./adminCommon";
import { adminRouteFromPath } from "./adminRoutes";
import { resetAdminShellForTests, showAdminRoute } from "./adminShell";

describe("adminShell SPA navigation", () => {
  beforeEach(() => {
    initI18n({ stored: "es" });
    resetAdminShellForTests();
    resetAdminNavStateForTests();
    document.body.innerHTML = `
      <div id="lang-slot" class="lang-bar"></div>
      <div id="admin-nav"></div>
      <div id="admin-club-tabs" hidden></div>
      <div id="open-kiosk-slot" class="kiosk-link-bar" hidden></div>
      <main id="main-content" class="admin-shell" data-page="admin-types">
        <h1>Tipos</h1>
        <form id="form"><input id="code" /><button type="submit">Save</button></form>
        <p id="types-status" role="status" aria-live="polite" hidden></p>
        <ul id="list"></ul>
      </main>
    `;
    window.history.replaceState({}, "", "/club-admin-types.html");
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    document.body.innerHTML = "";
    resetAdminShellForTests();
    resetAdminNavStateForTests();
    window.history.replaceState({}, "", "/");
  });

  it("resolves spa routes and maps checkin-qr to kiosk", () => {
    expect(adminRouteFromPath("/club-admin-types.html")?.id).toBe("types");
    expect(adminRouteFromPath("/club-admin-map.html")?.hub).toBe(true);
    expect(adminRouteFromPath("/club-admin-checkin-qr.html")?.id).toBe("kiosk");
    expect(adminRouteFromPath("/club-admin-kiosk-layout.html")).toBeNull();
  });

  it("switches tabs via pushState and updates main content", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url === "/api/club/me") {
          return new Response(
            JSON.stringify({ pilot: { name: "Admin", role: "admin" }, clubSlug: "demo" }),
            { status: 200 },
          );
        }
        if (url === "/api/admin/pending-counts") {
          return new Response(JSON.stringify({ pilots: 0, accessRequests: 0 }), { status: 200 });
        }
        if (url === "/api/admin/aircraft-types" || url === "/api/admin/aircraft") {
          return new Response(JSON.stringify({ types: [], aircraft: [] }), { status: 200 });
        }
        if (url.startsWith("/api/account/me") || url.startsWith("/api/auth/me")) {
          return new Response(
            JSON.stringify({
              authenticated: true,
              configured: true,
              canManageLibrary: false,
              account: { email: "a@b.c" },
              memberships: [],
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({}), { status: 200 });
      }),
    );

    const pushSpy = vi.spyOn(window.history, "pushState");
    await showAdminRoute("/club-admin-tails.html", { push: true });

    expect(pushSpy).toHaveBeenCalled();
    expect(window.location.pathname).toBe("/club-admin-tails.html");
    expect(document.querySelector("#tail-input")).not.toBeNull();
    expect(document.querySelector("#code")).toBeNull();
    expect(document.getElementById("admin-club-tabs")?.hidden).toBe(true);
  });

  it("treats kiosk-layout as a hard navigation target outside the spa", () => {
    expect(adminRouteFromPath("/club-admin-kiosk-layout.html")).toBeNull();
  });
});
