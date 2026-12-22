/** Anonymous public live-trails feed shared by the signed-out home globe and the public map. */

export const SCTB_TOBALABA = { lat: -33.456, lon: -70.548 } as const;

/** Poll interval for the home globe. Public responses are cached for 5s server-side. */
export const PUBLIC_LIVE_POLL_MS = 12_000;

/** Search radius around the viewer (or the public map's base). Server clamps 5..=500 km. */
export const PUBLIC_LIVE_RADIUS_KM = 50;

/** Tab-scoped preference. Off by default; never written to localStorage. */
export const LOW_ALT_STORAGE_KEY = "fv.publicLive.lowAlt";

export const GEO_LOCATE_HARD_TIMEOUT_MS = 5_000;

export type PublicTrailPoint = readonly [t: number, lat: number, lon: number, alt: number | null];

export type PublicTrailFlight = {
  flightId: string;
  tail: string;
  tailSource: "club" | "pilot";
  points: PublicTrailPoint[];
  pilotName?: string;
  clubName?: string;
  clubSlug?: string;
  trailMinutes?: number;
};

export type LatLon = { lat: number; lon: number };

export type HomeFeedMode = "pending" | "live" | "demo";

export type HomeFeedResult = { ok: boolean; flightCount: number };

export type HomeFeedStep = { mode: HomeFeedMode; action: "draw" | "demo" | "keep" };

type GeoPosition = { coords: { latitude: number; longitude: number } };

export type GeoReader = {
  getCurrentPosition(
    success: (pos: GeoPosition) => void,
    error?: () => void,
    options?: PositionOptions,
  ): void;
};

type StorageRead = { getItem(key: string): string | null };
type StorageWrite = { setItem(key: string, value: string): void; removeItem(key: string): void };

function finiteCoord(lat: number, lon: number): boolean {
  return (
    Number.isFinite(lat) &&
    Number.isFinite(lon) &&
    lat >= -90 &&
    lat <= 90 &&
    lon >= -180 &&
    lon <= 180
  );
}

export function fallbackCenter(geo: LatLon | null | undefined): LatLon {
  if (geo && finiteCoord(geo.lat, geo.lon)) return { lat: geo.lat, lon: geo.lon };
  return { lat: SCTB_TOBALABA.lat, lon: SCTB_TOBALABA.lon };
}

export function readBrowserCenter(
  geo?: GeoReader | null,
  opts?: { hardTimeoutMs?: number },
): Promise<LatLon | null> {
  const reader =
    geo === undefined
      ? typeof navigator !== "undefined"
        ? navigator.geolocation
        : null
      : geo;
  if (!reader) return Promise.resolve(null);
  const hardTimeoutMs = opts?.hardTimeoutMs ?? GEO_LOCATE_HARD_TIMEOUT_MS;
  const locate = new Promise<LatLon | null>((resolve) => {
    let settled = false;
    const finish = (value: LatLon | null) => {
      if (settled) return;
      settled = true;
      resolve(value);
    };
    try {
      reader.getCurrentPosition(
        (pos) => finish({ lat: pos.coords.latitude, lon: pos.coords.longitude }),
        () => finish(null),
        { enableHighAccuracy: false, timeout: 4_000, maximumAge: 120_000 },
      );
    } catch {
      finish(null);
    }
  });
  return Promise.race([
    locate,
    new Promise<LatLon | null>((resolve) => {
      window.setTimeout(() => resolve(null), hardTimeoutMs);
    }),
  ]);
}

export function readLowAltPref(storage: StorageRead | null | undefined): boolean {
  try {
    return storage?.getItem(LOW_ALT_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeLowAltPref(storage: StorageWrite, on: boolean): void {
  if (on) storage.setItem(LOW_ALT_STORAGE_KEY, "1");
  else storage.removeItem(LOW_ALT_STORAGE_KEY);
}

/** Guests never request the lowered floor. The server clamps anonymous callers to 300 ft. */
export function shouldRequestLowAltitude(signedIn: boolean, toggleOn: boolean): boolean {
  return signedIn && toggleOn;
}

export function lowAltToggleVisible(signedIn: boolean, viewActive: boolean): boolean {
  return signedIn && viewActive;
}

export function publicLiveTrailsUrl(
  center: LatLon,
  opts: { radiusKm?: number; lowAltitude?: boolean } = {},
): string {
  const params = new URLSearchParams();
  params.set("lat", String(center.lat));
  params.set("lon", String(center.lon));
  if (opts.radiusKm != null) params.set("radius_km", String(opts.radiusKm));
  if (opts.lowAltitude) params.set("min_agl_ft", "0");
  return `/api/public/live-trails?${params.toString()}`;
}

function parsePoint(raw: unknown): PublicTrailPoint | null {
  if (!Array.isArray(raw) || raw.length < 3) return null;
  const [t, lat, lon, alt] = raw;
  if (typeof t !== "number" || !Number.isFinite(t)) return null;
  if (typeof lat !== "number" || typeof lon !== "number" || !finiteCoord(lat, lon)) return null;
  let cleanAlt: number | null = null;
  if (typeof alt === "number" && Number.isFinite(alt)) cleanAlt = alt;
  return [t, lat, lon, cleanAlt];
}

export function parsePublicLiveFlights(raw: unknown): PublicTrailFlight[] {
  if (!raw || typeof raw !== "object") return [];
  const flights = (raw as { flights?: unknown }).flights;
  if (!Array.isArray(flights)) return [];
  const out: PublicTrailFlight[] = [];
  for (const item of flights) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    const flightId = typeof rec.flightId === "string" ? rec.flightId.trim() : "";
    const tail = typeof rec.tail === "string" ? rec.tail.trim() : "";
    if (!flightId || !tail) continue;
    const points: PublicTrailPoint[] = [];
    if (Array.isArray(rec.points)) {
      for (const point of rec.points) {
        const parsed = parsePoint(point);
        if (parsed) points.push(parsed);
      }
    }
    const flight: PublicTrailFlight = {
      flightId,
      tail,
      tailSource: rec.tailSource === "pilot" ? "pilot" : "club",
      points,
    };
    if (typeof rec.pilotName === "string" && rec.pilotName.trim()) {
      flight.pilotName = rec.pilotName.trim();
    }
    if (typeof rec.clubName === "string" && rec.clubName.trim()) {
      flight.clubName = rec.clubName.trim();
    }
    if (typeof rec.clubSlug === "string" && rec.clubSlug.trim()) {
      flight.clubSlug = rec.clubSlug.trim();
    }
    if (typeof rec.trailMinutes === "number" && Number.isFinite(rec.trailMinutes)) {
      flight.trailMinutes = rec.trailMinutes;
    }
    out.push(flight);
  }
  return out;
}

export function lastPublicPoint(flight: PublicTrailFlight): PublicTrailPoint | null {
  for (let i = flight.points.length - 1; i >= 0; i -= 1) {
    const point = flight.points[i];
    if (point) return point;
  }
  return null;
}

/** Personal (club-less) public flights that the club map payload does not already list. */
export function personalPublicFlightsNotIn(
  aircraft: readonly { flightId?: string }[],
  flights: readonly PublicTrailFlight[],
): PublicTrailFlight[] {
  const ids = new Set(
    aircraft.map((row) => row.flightId).filter((id): id is string => Boolean(id)),
  );
  return flights.filter(
    (flight) =>
      flight.tailSource === "pilot" &&
      Boolean(flight.flightId) &&
      !ids.has(flight.flightId) &&
      lastPublicPoint(flight) !== null,
  );
}

/**
 * Home globe: draw when the feed has flights. The vuelo-5 demo is only for an empty
 * feed or a failed first load. A later error keeps trails already on screen.
 */
export function nextHomeFeedMode(mode: HomeFeedMode, result: HomeFeedResult): HomeFeedStep {
  if (result.ok && result.flightCount > 0) return { mode: "live", action: "draw" };
  if (!result.ok && mode === "live") return { mode: "live", action: "keep" };
  if (mode === "demo") return { mode: "demo", action: "keep" };
  return { mode: "demo", action: "demo" };
}

export type HomePublicFeed = {
  /** Resolves after the first poll settles. */
  ready: Promise<void>;
  refresh: () => Promise<void>;
  stop: () => void;
};

export function startHomePublicFeed(opts: {
  signedIn: () => boolean;
  lowAltitude: () => boolean;
  locate?: () => Promise<LatLon | null>;
  fetchImpl?: typeof fetch;
  intervalMs?: number;
  isHidden?: () => boolean;
  onDraw: (flights: PublicTrailFlight[]) => void;
  onDemo: () => void;
}): HomePublicFeed {
  const locate = opts.locate ?? (() => readBrowserCenter());
  const fetchImpl = opts.fetchImpl ?? fetch;
  const intervalMs = opts.intervalMs ?? PUBLIC_LIVE_POLL_MS;
  const isHidden = opts.isHidden ?? (() => document.hidden);
  let stopped = false;
  let mode: HomeFeedMode = "pending";
  let timer: ReturnType<typeof setTimeout> | null = null;
  let center: LatLon | null = null;
  let inFlight = false;
  let initialPollStarted = false;

  async function resolveCenter(): Promise<LatLon> {
    if (center) return center;
    try {
      center = fallbackCenter(await locate());
    } catch {
      center = fallbackCenter(null);
    }
    return center;
  }

  function apply(result: HomeFeedResult, flights: PublicTrailFlight[]): void {
    if (stopped) return;
    const next = nextHomeFeedMode(mode, result);
    mode = next.mode;
    if (next.action === "draw") opts.onDraw(flights);
    else if (next.action === "demo") opts.onDemo();
  }

  async function poll(optsPoll?: { force?: boolean }): Promise<void> {
    if (stopped || inFlight) return;
    const force = Boolean(optsPoll?.force) || !initialPollStarted;
    if (isHidden() && !force) return;
    initialPollStarted = true;
    inFlight = true;
    try {
      const here = await resolveCenter();
      const lowAltitude = shouldRequestLowAltitude(opts.signedIn(), opts.lowAltitude());
      const url = publicLiveTrailsUrl(here, {
        radiusKm: PUBLIC_LIVE_RADIUS_KM,
        lowAltitude,
      });
      const res = await fetchImpl(url, { credentials: "same-origin" });
      if (!res.ok) throw new Error("public live trails");
      const flights = parsePublicLiveFlights(await res.json());
      apply({ ok: true, flightCount: flights.length }, flights);
    } catch {
      apply({ ok: false, flightCount: 0 }, []);
    } finally {
      inFlight = false;
    }
  }

  function arm(): void {
    if (timer != null) clearTimeout(timer);
    timer = null;
    if (stopped || isHidden()) return;
    timer = setTimeout(() => {
      timer = null;
      void poll().finally(arm);
    }, intervalMs);
  }

  function onVisibility(): void {
    if (stopped) return;
    if (isHidden()) {
      if (timer != null) clearTimeout(timer);
      timer = null;
      return;
    }
    void poll({ force: true }).finally(arm);
  }

  document.addEventListener("visibilitychange", onVisibility);
  const ready = poll({ force: true }).finally(arm);

  return {
    ready,
    refresh: () => poll(),
    stop: () => {
      stopped = true;
      if (timer != null) clearTimeout(timer);
      timer = null;
      document.removeEventListener("visibilitychange", onVisibility);
    },
  };
}
