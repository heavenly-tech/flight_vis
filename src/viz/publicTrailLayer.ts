import {
  BoundingSphere,
  Cartesian2,
  Cartesian3,
  Color,
  ConstantPositionProperty,
  ConstantProperty,
  DistanceDisplayCondition,
  HeadingPitchRange,
  HorizontalOrigin,
  LabelStyle,
  Math as CesiumMath,
  NearFarScalar,
  PointGraphics,
  VerticalOrigin,
  type CesiumWidget,
} from "cesium";
import { ensureGeoidLoading, isGeoidReady, mslToEllipsoid, onGeoidReady } from "../geo/geoid";
import { t } from "../i18n/index";
import type { PublicTrailPoint } from "../live/publicTrails";

export type PublicTrailDraw = {
  id: string;
  tail: string;
  tailSource: "club" | "pilot";
  points: readonly PublicTrailPoint[];
};

type DrawnFlight = {
  markerId: string;
  lineId: string;
};

function labelText(tail: string, tailSource: "club" | "pilot"): string {
  if (tailSource === "pilot") return `${tail} · ${t("common.pilotEntered")}`;
  return tail;
}

function pointAlt(lat: number, lon: number, altMsl: number | null): number {
  if (altMsl == null || !Number.isFinite(altMsl)) return 0;
  if (!isGeoidReady()) return altMsl;
  return mslToEllipsoid(lat, lon, altMsl);
}

function toCartesian(point: PublicTrailPoint): Cartesian3 {
  return Cartesian3.fromDegrees(point[2], point[1], pointAlt(point[1], point[2], point[3]));
}

/**
 * Multiple public live flights on the home Cesium widget.
 * Replaces entities in place so a poll does not blink the markers.
 */
export function createPublicTrailLayer(widget: CesiumWidget): {
  setFlights: (flights: readonly PublicTrailDraw[], opts?: { fly?: boolean }) => void;
  clear: () => void;
  destroy: () => void;
} {
  const drawn = new Map<string, DrawnFlight>();
  let last: readonly PublicTrailDraw[] = [];
  let framed = false;

  function removeFlight(id: string): void {
    const entry = drawn.get(id);
    if (!entry) return;
    widget.entities.removeById(entry.markerId);
    widget.entities.removeById(entry.lineId);
    drawn.delete(id);
  }

  function clear(): void {
    for (const id of [...drawn.keys()]) removeFlight(id);
    last = [];
  }

  function setFlights(flights: readonly PublicTrailDraw[], opts?: { fly?: boolean }): void {
    ensureGeoidLoading();
    last = flights;
    const nextIds = new Set<string>();
    const flyPositions: Cartesian3[] = [];

    for (const flight of flights) {
      if (!flight.id || flight.points.length === 0) continue;
      nextIds.add(flight.id);
      const cartesians = flight.points.map(toCartesian);
      const latest = cartesians[cartesians.length - 1];
      if (!latest) continue;
      flyPositions.push(latest);
      const color =
        flight.tailSource === "pilot"
          ? Color.fromCssColorString("#94a3b8")
          : Color.fromCssColorString("#67e8f9");
      const markerId = `public-live:${flight.id}`;
      const lineId = `public-live-line:${flight.id}`;
      const text = labelText(flight.tail, flight.tailSource);
      let entry = drawn.get(flight.id);
      if (!entry) {
        widget.entities.add({
          id: markerId,
          position: latest,
          point: new PointGraphics({
            pixelSize: 12,
            color: Color.WHITE,
            outlineColor: color,
            outlineWidth: 3,
            disableDepthTestDistance: Number.POSITIVE_INFINITY,
          }),
          label: {
            text,
            font: "600 13px Outfit, system-ui, sans-serif",
            fillColor: Color.WHITE,
            outlineColor: Color.BLACK,
            outlineWidth: 2,
            style: LabelStyle.FILL_AND_OUTLINE,
            showBackground: true,
            backgroundColor: Color.fromCssColorString("#10151d").withAlpha(0.82),
            backgroundPadding: new Cartesian2(7, 4),
            pixelOffset: new Cartesian2(0, -16),
            horizontalOrigin: HorizontalOrigin.CENTER,
            verticalOrigin: VerticalOrigin.BOTTOM,
            disableDepthTestDistance: Number.POSITIVE_INFINITY,
            scaleByDistance: new NearFarScalar(1_000, 1, 80_000, 0.65),
            distanceDisplayCondition: new DistanceDisplayCondition(0, 250_000),
          },
        });
        widget.entities.add({
          id: lineId,
          show: cartesians.length >= 2,
          polyline: {
            positions: cartesians.length >= 2 ? cartesians : [latest, latest],
            width: 3,
            material: color,
          },
        });
        entry = { markerId, lineId };
        drawn.set(flight.id, entry);
      } else {
        const marker = widget.entities.getById(markerId);
        if (marker) {
          marker.position = new ConstantPositionProperty(latest);
          if (marker.label) marker.label.text = new ConstantProperty(text);
        }
        const line = widget.entities.getById(lineId);
        if (line) {
          line.show = cartesians.length >= 2;
          if (line.polyline) {
            line.polyline.positions = new ConstantProperty(
              cartesians.length >= 2 ? cartesians : [latest, latest],
            );
          }
        }
      }
    }

    for (const id of [...drawn.keys()]) {
      if (!nextIds.has(id)) removeFlight(id);
    }
    widget.scene.requestRender();

    if (opts?.fly && !framed && flyPositions.length > 0) {
      framed = true;
      const sphere = BoundingSphere.fromPoints(flyPositions);
      const range = Math.max(sphere.radius * 2.4, 12_000);
      widget.camera.flyToBoundingSphere(sphere, {
        offset: new HeadingPitchRange(0, CesiumMath.toRadians(-48), range),
        duration: 1.1,
      });
    }
  }

  const offGeoid = onGeoidReady(() => {
    if (last.length === 0) return;
    setFlights(last, { fly: false });
  });

  return {
    setFlights,
    clear: () => {
      clear();
      framed = false;
      widget.scene.requestRender();
    },
    destroy: () => {
      offGeoid();
      clear();
    },
  };
}
