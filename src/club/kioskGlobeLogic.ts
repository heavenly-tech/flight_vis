import { KIOSK_MAP_FOLLOW_IDLE_MS } from "./kioskMapPan";
import type { KioskViewResult } from "./kioskMapView";

/** Re-export kiosk idle constant for globe follow reset (named in specs). */
export const KIOSK_GLOBE_FOLLOW_IDLE_MS = KIOSK_MAP_FOLLOW_IDLE_MS;

export type KioskGlobeInitFailureReason = "webgl_unavailable" | "cesium_init_failed";

export function shouldFallbackKioskMapTo2d(
  webglAvailable: boolean,
  cesiumInitSucceeded: boolean,
): boolean {
  return !webglAvailable || !cesiumInitSucceeded;
}

export function shouldResumeKioskGlobeFollowAfterIdle(
  elapsedMs: number,
  idleMs: number = KIOSK_GLOBE_FOLLOW_IDLE_MS,
): boolean {
  if (!Number.isFinite(elapsedMs) || elapsedMs < 0) return false;
  return elapsedMs >= Math.max(0, idleMs);
}

export type KioskGlobeCameraTarget =
  | { kind: "base"; lat: number; lon: number }
  | { kind: "aircraft"; focusKey: string; lat: number; lon: number }
  | { kind: "overview" };

/**
 * Picks the camera rig target from focus state and aircraft count.
 * When follow is paused (manual orbit), the caller keeps the current rig.
 */
export function resolveKioskGlobeCameraTarget(opts: {
  focusedKey: string | null;
  base: { lat: number; lon: number } | null;
  aircraft: ReadonlyArray<{ focusKey: string; lat: number; lon: number }>;
}): KioskGlobeCameraTarget | null {
  const { focusedKey, base, aircraft } = opts;
  if (focusedKey) {
    const ac = aircraft.find((a) => a.focusKey === focusedKey);
    if (ac) {
      return { kind: "aircraft", focusKey: ac.focusKey, lat: ac.lat, lon: ac.lon };
    }
  }
  if (aircraft.length > 1) {
    return { kind: "overview" };
  }
  if (aircraft.length === 1) {
    const ac = aircraft[0];
    return { kind: "aircraft", focusKey: ac.focusKey, lat: ac.lat, lon: ac.lon };
  }
  if (base) {
    return { kind: "base", lat: base.lat, lon: base.lon };
  }
  return null;
}

/** Mirrors 2D `data-view` for tests and accessibility hooks. */
export function kioskGlobeDataView(
  view: Pick<KioskViewResult, "viewType"> | null,
): KioskViewResult["viewType"] | "unknown" {
  return view?.viewType ?? "unknown";
}