import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearClubSessionCaches,
  getClubMe,
  getPendingCounts,
  peekCachedClubMe,
  peekCachedShell,
  resetClubSessionForTests,
  writeCachedShell,
} from "./clubSession";

describe("clubSession shared fetches and sessionStorage", () => {
  beforeEach(() => {
    resetClubSessionForTests();
    sessionStorage.clear();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    resetClubSessionForTests();
    sessionStorage.clear();
  });

  it("deduplicates concurrent /api/club/me fetches", async () => {
    let calls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        if (String(input) === "/api/club/me") {
          calls += 1;
          return new Response(
            JSON.stringify({ pilot: { name: "A", role: "admin" }, clubSlug: "demo" }),
            { status: 200 },
          );
        }
        return new Response("{}", { status: 404 });
      }),
    );

    const [a, b] = await Promise.all([getClubMe(), getClubMe()]);
    expect(calls).toBe(1);
    expect(a?.clubSlug).toBe("demo");
    expect(b?.clubSlug).toBe("demo");
    expect(peekCachedClubMe()?.clubSlug).toBe("demo");
  });

  it("deduplicates concurrent /api/admin/pending-counts fetches", async () => {
    let calls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        if (String(input) === "/api/admin/pending-counts") {
          calls += 1;
          return new Response(JSON.stringify({ pilots: 1, accessRequests: 2 }), { status: 200 });
        }
        return new Response("{}", { status: 404 });
      }),
    );

    const [a, b] = await Promise.all([getPendingCounts(), getPendingCounts()]);
    expect(calls).toBe(1);
    expect(a).toEqual({ pilots: 1, accessRequests: 2 });
    expect(b).toEqual({ pilots: 1, accessRequests: 2 });
  });

  it("clearClubSessionCaches removes sessionStorage shell and club me", () => {
    writeCachedShell({
      email: "a@b.c",
      initials: "AB",
      role: "admin",
      activeMembershipId: "m1",
      memberships: [],
      pendingRequests: 0,
      auth: { authenticated: true, configured: true, canManageLibrary: true },
    });
    sessionStorage.setItem(
      "fv-club-me-cache",
      JSON.stringify({ at: Date.now(), value: { clubSlug: "x" } }),
    );
    expect(peekCachedShell()?.email).toBe("a@b.c");
    clearClubSessionCaches();
    expect(peekCachedShell()).toBeNull();
    expect(peekCachedClubMe()).toBeNull();
  });
});
