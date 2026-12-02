/** Matches server `kiosk_qr` draw-distance policy. */
export const KIOSK_DRAW_DISTANCE_KM_MIN = 5;
export const KIOSK_DRAW_DISTANCE_KM_MAX = 80;
export const KIOSK_DRAW_DISTANCE_KM_DEFAULT = 20;
export const KIOSK_DRAW_DISTANCE_KM_STEP = 5;

export function clampKioskDrawDistanceKm(km: number | undefined | null): number {
  const raw = typeof km === "number" && Number.isFinite(km) ? Math.round(km) : KIOSK_DRAW_DISTANCE_KM_DEFAULT;
  if (raw < KIOSK_DRAW_DISTANCE_KM_MIN) return KIOSK_DRAW_DISTANCE_KM_DEFAULT;
  const clamped = Math.min(KIOSK_DRAW_DISTANCE_KM_MAX, Math.max(KIOSK_DRAW_DISTANCE_KM_MIN, raw));
  return (
    Math.round(clamped / KIOSK_DRAW_DISTANCE_KM_STEP) * KIOSK_DRAW_DISTANCE_KM_STEP
  );
}

export function drawDistanceKmToMeters(km: number): number {
  return clampKioskDrawDistanceKm(km) * 1000;
}