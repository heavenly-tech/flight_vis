import { describe, expect, it } from "vitest";
import { clampKioskDrawDistanceKm } from "./kioskDrawDistance";

describe("clampKioskDrawDistanceKm", () => {
  it("defaults null/undefined and sub-min to 20", () => {
    expect(clampKioskDrawDistanceKm(null)).toBe(20);
    expect(clampKioskDrawDistanceKm(undefined)).toBe(20);
    expect(clampKioskDrawDistanceKm(4)).toBe(20);
  });

  it("snaps to 5 km steps within 5..80", () => {
    expect(clampKioskDrawDistanceKm(22)).toBe(20);
    expect(clampKioskDrawDistanceKm(23)).toBe(25);
    expect(clampKioskDrawDistanceKm(77)).toBe(75);
    expect(clampKioskDrawDistanceKm(81)).toBe(80);
  });
});