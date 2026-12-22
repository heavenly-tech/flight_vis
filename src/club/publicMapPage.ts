import { startClubPage } from "./i18nPage";
import { apiErrorMessage, t } from "../i18n/index";
import {
  DEFAULT_TRAIL_MINUTES,
  parseTrailMinutes,
  type FlightTrail,
  type TrailPoint,
} from "./liveTrail";
import {
  fallbackCenter,
  lastPublicPoint,
  personalPublicFlightsNotIn,
  publicLiveTrailsUrl,
  PUBLIC_LIVE_RADIUS_KM,
  readBrowserCenter,
  readLowAltPref,
  shouldRequestLowAltitude,
  writeLowAltPref,
  type PublicTrailFlight,
  parsePublicLiveFlights,
} from "../live/publicTrails";
import {
  aircraftSourceBadgeLabel,
  formatAircraftListLabel,
  parsePublicMapPayload,
  renderClubTileMap,
  type PublicMapAircraft,
  type PublicMapPayload,
} from "./tileMapRenderer";

const POLL_INTERVAL_MS = 5000;

function requireEl(id: string): HTMLElement {
  const el = document.getElementById(id);
  if (!el) throw new Error(`public-map element missing: #${id}`);
  return el;
}

const mapEl = requireEl("public-map");
const listEl = requireEl("list");
const clubNameEl = requireEl("club-name");
const baseBadgeEl = document.getElementById("base-badge");
const emptyStateEl = requireEl("empty-state");
const errorEl = requireEl("map-error");

const clubParam = new URLSearchParams(location.search).get("club");
const mapUrl = clubParam
  ? `/api/club/map/public?club=${encodeURIComponent(clubParam)}`
  : "/api/club/map/public";

let lastPayload: PublicMapPayload | null = null;
let lastTrails: PublicTrailFlight[] = [];
let lastErrorKey: string | null = null;
let signedIn = false;
let mapCenter: { lat: number; lon: number } | null = null;

const lowAltToggle = document.getElementById("low-alt-toggle");
const lowAltInput = document.querySelector<HTMLInputElement>("#low-alt-input");

function personalExtras(payload: PublicMapPayload, flights: readonly PublicTrailFlight[]): {
  aircraft: PublicMapAircraft[];
  trails: FlightTrail[];
} {
  const aircraft: PublicMapAircraft[] = [];
  const trails: FlightTrail[] = [];
  for (const flight of personalPublicFlightsNotIn(payload.aircraft, flights)) {
    const point = lastPublicPoint(flight);
    if (!point) continue;
    aircraft.push({
      tail: flight.tail,
      tailSource: "pilot",
      flightId: flight.flightId,
      pilotName: flight.pilotName,
      lat: point[1],
      lon: point[2],
      fixT: point[0],
      clubName: flight.clubName,
      clubSlug: flight.clubSlug,
    });
    const points: TrailPoint[] = flight.points.map((p) => [p[0], p[1], p[2]]);
    if (points.length >= 2) {
      trails.push({
        flightId: flight.flightId,
        tail: flight.tail,
        tailSource: "pilot",
        trailMinutes: parseTrailMinutes(flight.trailMinutes, DEFAULT_TRAIL_MINUTES),
        points,
      });
    }
  }
  return { aircraft, trails };
}

function syncLowAltToggle(): void {
  if (!lowAltToggle || !lowAltInput) return;
  lowAltToggle.hidden = !signedIn;
  if (signedIn) lowAltInput.checked = readLowAltPref(sessionStorage);
}

function paintState(payload: PublicMapPayload, flights: readonly PublicTrailFlight[] = lastTrails): void {
  const pageTitle = t("club.publicMap.title");
  delete clubNameEl.dataset.i18n;
  if (payload.clubName) {
    clubNameEl.textContent = payload.clubName;
    document.title = `${payload.clubName} · ${pageTitle}`;
  } else {
    clubNameEl.textContent = pageTitle;
    document.title = pageTitle;
  }

  if (baseBadgeEl) {
    if (payload.base?.icao) {
      baseBadgeEl.textContent = payload.base.icao;
      baseBadgeEl.hidden = false;
    } else {
      baseBadgeEl.hidden = true;
    }
  }

  errorEl.hidden = true;
  const extras = personalExtras(payload, flights);
  const aircraft = [...payload.aircraft, ...extras.aircraft];
  renderClubTileMap(mapEl, {
    base: payload.base,
    aircraft,
    trails: extras.trails,
  });

  if (aircraft.length === 0) {
    listEl.replaceChildren();
    emptyStateEl.textContent = t("club.publicMap.empty");
    emptyStateEl.hidden = false;
    return;
  }

  emptyStateEl.hidden = true;
  listEl.replaceChildren(
    ...aircraft.map((row) => {
      const li = document.createElement("li");
      li.setAttribute("data-tail", row.tail);
      if (row.tailSource) {
        li.setAttribute("data-tail-source", row.tailSource);
      }
      const badgeLabel = aircraftSourceBadgeLabel(row);
      if (badgeLabel) {
        li.className =
          row.tailSource === "pilot" ? "is-non-club is-pilot-tail" : "is-non-club";
        li.setAttribute("data-non-club", "true");
        if (row.otherClub === true) {
          li.setAttribute("data-other-club", "true");
        }
      }
      li.textContent = formatAircraftListLabel(row);
      return li;
    }),
  );
}

function paintError(rawError: string | null): void {
  lastPayload = null;
  lastErrorKey = rawError;
  clubNameEl.textContent = t("club.publicMap.title");
  if (baseBadgeEl) baseBadgeEl.hidden = true;
  emptyStateEl.hidden = true;
  listEl.replaceChildren();
  errorEl.textContent = rawError ? apiErrorMessage(rawError) : t("club.publicMap.unavailable");
  errorEl.hidden = false;
  renderClubTileMap(mapEl, { base: null, aircraft: [] });
}

async function fetchMapData(): Promise<
  { ok: true; payload: PublicMapPayload } | { ok: false; error: string | null }
> {
  try {
    const res = await fetch(mapUrl, { credentials: "same-origin" });
    if (!res.ok) {
      const errBody = (await res.json().catch(() => ({}))) as { error?: unknown };
      const errStr = typeof errBody.error === "string" ? errBody.error : null;
      return { ok: false, error: errStr };
    }
    const raw = (await res.json()) as unknown;
    return { ok: true, payload: parsePublicMapPayload(raw) };
  } catch {
    return { ok: false, error: null };
  }
}

async function resolveMapCenter(base: PublicMapPayload["base"]): Promise<{ lat: number; lon: number }> {
  if (base) return { lat: base.lat, lon: base.lon };
  if (mapCenter) return mapCenter;
  mapCenter = fallbackCenter(await readBrowserCenter());
  return mapCenter;
}

async function fetchPublicTrails(base: PublicMapPayload["base"]): Promise<PublicTrailFlight[]> {
  try {
    const center = await resolveMapCenter(base);
    const url = publicLiveTrailsUrl(center, {
      radiusKm: PUBLIC_LIVE_RADIUS_KM,
      lowAltitude: shouldRequestLowAltitude(signedIn, Boolean(lowAltInput?.checked)),
    });
    const res = await fetch(url, { credentials: "same-origin" });
    if (!res.ok) return [];
    return parsePublicLiveFlights(await res.json());
  } catch {
    return [];
  }
}

async function detectSignedIn(): Promise<boolean> {
  try {
    const res = await fetch("/api/auth/me", { credentials: "same-origin" });
    if (!res.ok) return false;
    const body = (await res.json()) as { authenticated?: unknown };
    return body.authenticated === true;
  } catch {
    return false;
  }
}

async function refresh(): Promise<void> {
  const result = await fetchMapData();
  if (result.ok) {
    lastPayload = result.payload;
    lastErrorKey = null;
    lastTrails = await fetchPublicTrails(result.payload.base);
    paintState(result.payload, lastTrails);
  } else if (!lastPayload) {
    paintError(result.error);
  }
}

// Kick off i18n and initial map fetch in parallel so club name + map show immediately.
const [_, initial, signedInNow] = await Promise.all([
  startClubPage({ persistUser: false }),
  fetchMapData(),
  detectSignedIn(),
]);
signedIn = signedInNow;
syncLowAltToggle();

if (initial.ok) {
  lastPayload = initial.payload;
  lastTrails = await fetchPublicTrails(initial.payload.base);
  paintState(initial.payload, lastTrails);
} else {
  paintError(initial.error);
}

lowAltInput?.addEventListener("change", () => {
  if (!lowAltInput || !signedIn) return;
  writeLowAltPref(sessionStorage, lowAltInput.checked);
  void refresh();
});

window.addEventListener("resize", () => {
  if (lastPayload) {
    paintState(lastPayload, lastTrails);
  } else {
    renderClubTileMap(mapEl, { base: null, aircraft: [] });
  }
});

window.addEventListener("fv-locale-change", () => {
  if (lastPayload) {
    paintState(lastPayload);
  } else if (lastErrorKey !== null || !errorEl.hidden) {
    paintError(lastErrorKey);
  }
});

window.setInterval(() => {
  void refresh();
}, POLL_INTERVAL_MS);
