import { describe, expect, it } from "vitest";
import { FV_GPX_NS_CANONICAL } from "../live/fvGpxDom";
import { parseGpx } from "./parseGpx";

describe("parseGpx fv extensions", () => {
  it("reads fv:speed from server-style export inside extensions", () => {
    const xml = `<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:fv="${FV_GPX_NS_CANONICAL}">
  <trk><name>Server export</name><trkseg>
    <trkpt lat="-33.45" lon="-70.65">
      <ele>1200</ele>
      <time>2024-06-01T14:00:00.000Z</time>
      <extensions><fv:speed>22.5</fv:speed></extensions>
    </trkpt>
    <trkpt lat="-33.44" lon="-70.64">
      <ele>1210</ele>
      <time>2024-06-01T14:01:00.000Z</time>
      <extensions><fv:speed>24.0</fv:speed></extensions>
    </trkpt>
  </trkseg></trk>
</gpx>`;
    const flight = parseGpx(xml, "srv.gpx");
    expect(flight.points[0].speedMps).toBeCloseTo(22.5, 3);
    expect(flight.points[1].speedMps).toBeCloseTo(24.0, 3);
    expect(flight.maxSpeedMps).toBeCloseTo(24.0, 3);
  });

  it("reads fv fields when a non-fv prefix is bound to the canonical URI", () => {
    const xml = `<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1" xmlns:hx="${FV_GPX_NS_CANONICAL}">
  <trk><name>Alt prefix</name><trkseg>
    <trkpt lat="-33.0" lon="-70.0">
      <ele>500</ele>
      <time>2024-06-01T12:00:00.000Z</time>
      <extensions>
        <hx:speed>18.0</hx:speed>
        <hx:altRef>wgs84_ellipsoid</hx:altRef>
        <hx:accuracy>3.5</hx:accuracy>
      </extensions>
    </trkpt>
    <trkpt lat="-33.01" lon="-70.01">
      <ele>510</ele>
      <time>2024-06-01T12:01:00.000Z</time>
      <extensions><hx:speed>19.0</hx:speed></extensions>
    </trkpt>
  </trkseg></trk>
</gpx>`;
    const flight = parseGpx(xml, "alt.gpx");
    expect(flight.points[0].speedMps).toBeCloseTo(18.0, 3);
    expect(flight.points[0].accuracyM).toBeCloseTo(3.5, 1);
  });
});