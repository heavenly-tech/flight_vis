import { Math as CesiumMath } from "cesium";
import { describe, expect, it } from "vitest";
import {
  rectangleForRadiusMeters,
  tileFullyOutsideRadius,
  tileGeographicCenterInRadius,
} from "./kioskGlobeDrawLimit";

describe("kioskGlobeDrawLimit", () => {
  const base = { lat: -33.456, lon: -70.548 };

  it("builds a bounded rectangle around center", () => {
    const rect = rectangleForRadiusMeters(base.lat, base.lon, 20_000);
    expect(CesiumMath.toDegrees(rect.west)).toBeLessThan(base.lon);
    expect(CesiumMath.toDegrees(rect.east)).toBeGreaterThan(base.lon);
    expect(CesiumMath.toDegrees(rect.south)).toBeLessThan(base.lat);
    expect(CesiumMath.toDegrees(rect.north)).toBeGreaterThan(base.lat);
  });

  it("classifies tile centers inside vs outside radius", () => {
    const level = 12;
    const tiles = 2 ** level;
    const x = Math.floor(((base.lon + 180) / 360) * tiles);
    const y = Math.floor(((1 - base.lat / 180) * tiles) / 2 - 0.5);
    expect(tileGeographicCenterInRadius(level, x, y, base, 25_000)).toBe(true);
    expect(tileGeographicCenterInRadius(level, 0, 0, base, 20_000)).toBe(false);
  });

  it("keeps tiles overlapping the window and drops only fully outside tiles", () => {
    const level = 10;
    const tiles = 2 ** level;
    const x = Math.floor(((base.lon + 180) / 360) * tiles);
    const y = Math.floor(((1 - base.lat / 180) * tiles) / 2 - 0.5);
    expect(tileFullyOutsideRadius(level, x, y, base, 25_000)).toBe(false);
    expect(tileFullyOutsideRadius(level, 0, 0, base, 20_000)).toBe(true);
  });
});