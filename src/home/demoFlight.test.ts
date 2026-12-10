import { beforeEach, describe, expect, it } from "vitest";
import {
  DEMO_FLIGHT_SLUG,
  demoVisibilityStorageKey,
  globeDemoFallbackEnabled,
  isDemoFlightSlug,
  readDemoFlightVisible,
  writeDemoFlightVisible,
} from "./demoFlight";

describe("demoFlight helpers", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("recognizes the seeded demo slug", () => {
    expect(isDemoFlightSlug(DEMO_FLIGHT_SLUG)).toBe(true);
    expect(isDemoFlightSlug("vuelo-6")).toBe(false);
  });

  it("stores visibility per account id", () => {
    expect(demoVisibilityStorageKey("acc-1")).toBe("fv-home-demo-visible:acc-1");
    writeDemoFlightVisible("acc-1", false);
    expect(readDemoFlightVisible("acc-1")).toBe(false);
    expect(readDemoFlightVisible("acc-2")).toBe(true);
  });

  it("globe fallback skips demo for logged-in users who hid it", () => {
    writeDemoFlightVisible("acc-1", false);
    expect(globeDemoFallbackEnabled(true, "acc-1")).toBe(false);
    expect(globeDemoFallbackEnabled(false, "acc-1")).toBe(true);
    expect(globeDemoFallbackEnabled(true, "acc-2")).toBe(true);
  });
});