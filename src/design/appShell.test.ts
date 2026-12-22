import { afterEach, describe, expect, it, vi } from "vitest";
import { loadAppShellState } from "./appShell";

describe("loadAppShellState", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("returns null when Node fetch rejects relative /api URLs (no throw)", async () => {
    // Match CI: real undici fetch cannot parse "/api/account/me" without a base URL.
    vi.stubGlobal("fetch", (input: RequestInfo | URL) =>
      Promise.reject(new TypeError(`Failed to parse URL from ${String(input)}`)),
    );
    await expect(loadAppShellState()).resolves.toBeNull();
  });

  it("loads shell state when account me and auth succeed", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url === "/api/account/me") {
          return new Response(
            JSON.stringify({
              account: { email: "pilot@club.cl" },
              activeMembershipId: "m1",
              memberships: [
                {
                  id: "m1",
                  status: "active",
                  role: "admin",
                  slug: "demo",
                  name: "Demo",
                },
              ],
            }),
            { status: 200 },
          );
        }
        if (url === "/api/auth/me") {
          return new Response(
            JSON.stringify({
              authenticated: true,
              configured: true,
              canManageLibrary: true,
            }),
            { status: 200 },
          );
        }
        if (url === "/api/admin/pending-counts") {
          return new Response(JSON.stringify({ pilots: 1, accessRequests: 2 }), { status: 200 });
        }
        return new Response("{}", { status: 404 });
      }),
    );
    const shell = await loadAppShellState();
    expect(shell).not.toBeNull();
    expect(shell?.email).toBe("pilot@club.cl");
    expect(shell?.role).toBe("admin");
    // Shell badge uses access-request count only (not pilots).
    expect(shell?.pendingRequests).toBe(2);
  });
});
