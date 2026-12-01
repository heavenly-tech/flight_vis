import { describe, expect, it } from "vitest";
import {
  KIOSK_GLOBE_FOLLOW_IDLE_MS,
  resolveKioskGlobeCameraTarget,
  shouldFallbackKioskMapTo2d,
  shouldResumeKioskGlobeFollowAfterIdle,
} from "./kioskGlobeLogic";

describe("kioskGlobeLogic", () => {
  it("flags 2D fallback when WebGL or Cesium init fails", () => {
    expect(shouldFallbackKioskMapTo2d(false, true)).toBe(true);
    expect(shouldFallbackKioskMapTo2d(true, false)).toBe(true);
    expect(shouldFallbackKioskMapTo2d(true, true)).toBe(false);
  });

  it("resumes follow after the kiosk idle window", () => {
    expect(shouldResumeKioskGlobeFollowAfterIdle(KIOSK_GLOBE_FOLLOW_IDLE_MS - 1)).toBe(false);
    expect(shouldResumeKioskGlobeFollowAfterIdle(KIOSK_GLOBE_FOLLOW_IDLE_MS)).toBe(true);
    expect(shouldResumeKioskGlobeFollowAfterIdle(90_000, 60_000)).toBe(true);
  });

  it("selects aircraft focus, overview, and base targets", () => {
    const base = { lat: -33.45, lon: -70.55 };
    const aircraft = [
      { focusKey: "f1", lat: -33.5, lon: -70.6 },
      { focusKey: "f2", lat: -33.48, lon: -70.58 },
    ];
    expect(
      resolveKioskGlobeCameraTarget({ focusedKey: "f1", base, aircraft }).kind,
    ).toBe("aircraft");
    expect(
      resolveKioskGlobeCameraTarget({ focusedKey: null, base, aircraft }).kind,
    ).toBe("overview");
    expect(
      resolveKioskGlobeCameraTarget({ focusedKey: null, base, aircraft: [aircraft[0]] }).kind,
    ).toBe("aircraft");
    expect(
      resolveKioskGlobeCameraTarget({ focusedKey: null, base, aircraft: [] }).kind,
    ).toBe("base");
  });
});