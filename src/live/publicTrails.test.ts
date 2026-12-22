import { afterEach, describe, expect, it, vi } from "vitest";
import {
  GEO_LOCATE_HARD_TIMEOUT_MS,
  SCTB_TOBALABA,
  fallbackCenter,
  lowAltToggleVisible,
  nextHomeFeedMode,
  parsePublicLiveFlights,
  personalPublicFlightsNotIn,
  publicLiveTrailsUrl,
  readBrowserCenter,
  readLowAltPref,
  shouldRequestLowAltitude,
  startHomePublicFeed,
  writeLowAltPref,
  type GeoReader,
} from "./publicTrails";

describe("public live trails", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("falls back to SCTB Tobalaba when geolocation is missing", () => {
    expect(fallbackCenter(null)).toEqual({ lat: SCTB_TOBALABA.lat, lon: SCTB_TOBALABA.lon });
    expect(fallbackCenter({ lat: Number.NaN, lon: 1 })).toEqual({
      lat: SCTB_TOBALABA.lat,
      lon: SCTB_TOBALABA.lon,
    });
    expect(fallbackCenter({ lat: -33.4, lon: -70.6 })).toEqual({ lat: -33.4, lon: -70.6 });
  });

  it("omits min_agl_ft unless a signed-in viewer turns the low-altitude toggle on", () => {
    const center = { lat: -33.45, lon: -70.6 };
    const plain = publicLiveTrailsUrl(center, { radiusKm: 50, lowAltitude: false });
    expect(plain).toContain("lat=-33.45");
    expect(plain).toContain("lon=-70.6");
    expect(plain).toContain("radius_km=50");
    expect(plain).not.toContain("min_agl_ft");

    expect(shouldRequestLowAltitude(false, true)).toBe(false);
    expect(shouldRequestLowAltitude(true, false)).toBe(false);
    expect(shouldRequestLowAltitude(true, true)).toBe(true);
    expect(publicLiveTrailsUrl(center, { radiusKm: 50, lowAltitude: true })).toContain(
      "min_agl_ft=0",
    );
    expect(lowAltToggleVisible(false, true)).toBe(false);
    expect(lowAltToggleVisible(true, true)).toBe(true);
    expect(lowAltToggleVisible(true, false)).toBe(false);
  });

  it("keeps the low-altitude preference in the provided session store only", () => {
    const storage = new Map<string, string>();
    const session = {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => {
        storage.set(key, value);
      },
      removeItem: (key: string) => {
        storage.delete(key);
      },
    };
    expect(readLowAltPref(session)).toBe(false);
    writeLowAltPref(session, true);
    expect(readLowAltPref(session)).toBe(true);
    writeLowAltPref(session, false);
    expect(readLowAltPref(session)).toBe(false);
  });

  it("parses public flights and keeps personal ones the club map does not already show", () => {
    const flights = parsePublicLiveFlights({
      flights: [
        {
          flightId: "club-1",
          tail: "CC-CLB",
          tailSource: "club",
          points: [[1, -33.45, -70.55, 800]],
        },
        {
          flightId: "pilot-1",
          tail: "CC-OWN",
          tailSource: "pilot",
          pilotName: "Ada",
          points: [
            [1, -33.46, -70.56, null],
            [2, 99, -70.56, 10],
            [3, -33.47, -70.57, 900],
          ],
        },
        { flightId: "", tail: "CC-BAD", tailSource: "pilot", points: [] },
      ],
    });
    expect(flights).toHaveLength(2);
    expect(flights[1]?.points).toEqual([
      [1, -33.46, -70.56, null],
      [3, -33.47, -70.57, 900],
    ]);
    expect(flights[1]?.pilotName).toBe("Ada");
    const extra = personalPublicFlightsNotIn([{ flightId: "club-1" }, {}], flights);
    expect(extra.map((flight) => flight.flightId)).toEqual(["pilot-1"]);
    expect(personalPublicFlightsNotIn([{ flightId: "pilot-1" }], flights)).toEqual([]);
  });

  it("shows the demo only when the feed is empty or the first load fails", () => {
    expect(nextHomeFeedMode("pending", { ok: true, flightCount: 2 })).toEqual({
      mode: "live",
      action: "draw",
    });
    expect(nextHomeFeedMode("pending", { ok: true, flightCount: 0 })).toEqual({
      mode: "demo",
      action: "demo",
    });
    expect(nextHomeFeedMode("pending", { ok: false, flightCount: 0 })).toEqual({
      mode: "demo",
      action: "demo",
    });
    expect(nextHomeFeedMode("demo", { ok: true, flightCount: 0 })).toEqual({
      mode: "demo",
      action: "keep",
    });
    expect(nextHomeFeedMode("live", { ok: false, flightCount: 0 })).toEqual({
      mode: "live",
      action: "keep",
    });
    expect(nextHomeFeedMode("live", { ok: true, flightCount: 0 })).toEqual({
      mode: "demo",
      action: "demo",
    });
    expect(nextHomeFeedMode("demo", { ok: true, flightCount: 1 })).toEqual({
      mode: "live",
      action: "draw",
    });
  });

  it("polls around the fallback center, pauses while hidden, and sends min_agl_ft=0 only when asked", async () => {
    const urls: string[] = [];
    let flights: unknown[] = [];
    let hidden = false;
    let demos = 0;
    let draws = 0;
    const feed = startHomePublicFeed({
      signedIn: () => true,
      lowAltitude: () => false,
      locate: async () => null,
      intervalMs: 60_000,
      isHidden: () => hidden,
      fetchImpl: async (input) => {
        urls.push(String(input));
        return new Response(JSON.stringify({ flights }), { status: 200 });
      },
      onDraw: () => {
        draws += 1;
      },
      onDemo: () => {
        demos += 1;
      },
    });
    try {
      await feed.ready;
      expect(urls).toHaveLength(1);
      expect(urls[0]).toContain("lat=-33.456");
      expect(urls[0]).toContain("lon=-70.548");
      expect(urls[0]).not.toContain("min_agl_ft");
      expect(demos).toBe(1);
      expect(draws).toBe(0);

      hidden = true;
      document.dispatchEvent(new Event("visibilitychange"));
      await new Promise((resolve) => setTimeout(resolve, 90));
      expect(urls).toHaveLength(1);

      hidden = false;
      flights = [
        {
          flightId: "f1",
          tail: "CC-LIVE",
          tailSource: "club",
          points: [[1, -33.45, -70.55, 1000]],
        },
      ];
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.waitFor(() => expect(draws).toBe(1));
      expect(demos).toBe(1);
    } finally {
      feed.stop();
    }
  });

  it("still runs the initial poll when the document starts hidden", async () => {
    const urls: string[] = [];
    let demos = 0;
    const feed = startHomePublicFeed({
      signedIn: () => false,
      lowAltitude: () => false,
      locate: async () => null,
      intervalMs: 60_000,
      isHidden: () => true,
      fetchImpl: async (input) => {
        urls.push(String(input));
        return new Response(JSON.stringify({ flights: [] }), { status: 200 });
      },
      onDraw: () => undefined,
      onDemo: () => {
        demos += 1;
      },
    });
    try {
      await feed.ready;
      expect(urls).toHaveLength(1);
      expect(demos).toBe(1);
    } finally {
      feed.stop();
    }
  });

  it("times out locate() when geolocation never answers", async () => {
    vi.useFakeTimers();
    const hanging: GeoReader = {
      getCurrentPosition() {
        return;
      },
    };
    const pending = readBrowserCenter(hanging, { hardTimeoutMs: GEO_LOCATE_HARD_TIMEOUT_MS });
    const probe = Promise.race([
      pending.then((value) => ({ done: true as const, value })),
      Promise.resolve({ done: false as const, value: null }),
    ]);
    await expect(probe).resolves.toEqual({ done: false, value: null });
    vi.advanceTimersByTime(GEO_LOCATE_HARD_TIMEOUT_MS);
    await expect(pending).resolves.toBeNull();
    vi.useRealTimers();
  });
});
