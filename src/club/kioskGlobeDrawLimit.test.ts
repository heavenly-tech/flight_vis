import { Cartographic, Math as CesiumMath, WebMercatorTilingScheme } from "cesium";
import { describe, expect, it } from "vitest";
import { drawDistanceKmToMeters } from "./kioskDrawDistance";
import {
  rectangleForRadiusMeters,
  tileFullyOutsideRadius,
} from "./kioskGlobeDrawLimit";

describe("kioskGlobeDrawLimit", () => {
  /** Club demo base (SCTB fixture coordinates). */
  const base = { lat: -33.456, lon: -70.548 };
  const clubTileLevel = 12;
  const clubTileX = 1245;
  /** Web Mercator row for the club base (linear-lat math wrongly yielded y=2467). */
  const clubTileY = 2452;
  const buggyLinearLatY = 2467;

  const tiling = new WebMercatorTilingScheme();

  it("builds a bounded rectangle around center", () => {
    const rect = rectangleForRadiusMeters(base.lat, base.lon, 20_000);
    expect(CesiumMath.toDegrees(rect.west)).toBeLessThan(base.lon);
    expect(CesiumMath.toDegrees(rect.east)).toBeGreaterThan(base.lon);
    expect(CesiumMath.toDegrees(rect.south)).toBeLessThan(base.lat);
    expect(CesiumMath.toDegrees(rect.north)).toBeGreaterThan(base.lat);
  });

  it("maps the club base to zoom-12 tile x=1245 y=2452", () => {
    const carto = Cartographic.fromDegrees(base.lon, base.lat);
    const xy = tiling.positionToTileXY(carto, clubTileLevel);
    expect(xy?.x).toBe(clubTileX);
    expect(xy?.y).toBe(clubTileY);
  });

  it("never culls the club Web Mercator tile for kiosk draw radii 5–80 km", () => {
    for (let km = 5; km <= 80; km += 5) {
      const radiusM = drawDistanceKmToMeters(km);
      expect(tileFullyOutsideRadius(clubTileLevel, clubTileX, clubTileY, base, radiusM)).toBe(
        false,
      );
    }
  });

  it("would have mis-culled the club under the old linear-lat row index", () => {
    const radiusM = drawDistanceKmToMeters(20);
    expect(tileFullyOutsideRadius(clubTileLevel, clubTileX, buggyLinearLatY, base, radiusM)).toBe(
      true,
    );
  });

  it("still drops tiles far from the club window", () => {
    expect(tileFullyOutsideRadius(clubTileLevel, 0, 0, base, 20_000)).toBe(true);
  });
});