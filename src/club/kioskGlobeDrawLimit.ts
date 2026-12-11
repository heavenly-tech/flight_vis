import {
  Cartesian3,
  Math as CesiumMath,
  Rectangle,
  WebMercatorTilingScheme,
  type CesiumWidget,
} from "cesium";
import { HAZE_COLOR_HEX } from "../viz/globeScene";
import { drawDistanceKmToMeters } from "./kioskDrawDistance";

export type DrawLimitCenter = { lat: number; lon: number };

/** Overview / follow camera range (m); keep far plane beyond this plus draw window. */
const KIOSK_OVERVIEW_CAMERA_ALTITUDE_M = 24_000;
const FRUSTUM_FAR_MAX_M = 2_000_000;
const FRUSTUM_FAR_SLACK_M = 8_000;

const WEB_MERCATOR = new WebMercatorTilingScheme();

export function rectangleForRadiusMeters(lat: number, lon: number, radiusM: number): Rectangle {
  const latRad = CesiumMath.toRadians(lat);
  const latDelta = radiusM / 111_320;
  const lonDelta = radiusM / (111_320 * Math.cos(latRad));
  return Rectangle.fromDegrees(
    lon - lonDelta,
    lat - latDelta,
    lon + lonDelta,
    lat + latDelta,
  );
}

type TileCorner = "nw" | "ne" | "sw" | "se";

function tileCornerDegrees(
  level: number,
  x: number,
  y: number,
  corner: TileCorner,
): { lat: number; lon: number } {
  const rect = WEB_MERCATOR.tileXYToRectangle(x, y, level);
  const lon = CesiumMath.toDegrees(corner === "ne" || corner === "se" ? rect.east : rect.west);
  const lat = CesiumMath.toDegrees(corner === "nw" || corner === "ne" ? rect.north : rect.south);
  return { lat, lon };
}

function pointWithinRadius(
  lat: number,
  lon: number,
  center: DrawLimitCenter,
  radiusM: number,
): boolean {
  const c = Cartesian3.fromDegrees(center.lon, center.lat, 0);
  const p = Cartesian3.fromDegrees(lon, lat, 0);
  return Cartesian3.distance(c, p) <= radiusM;
}

/** True when every corner lies outside the draw circle (safe to skip terrain tile). */
export function tileFullyOutsideRadius(
  level: number,
  x: number,
  y: number,
  center: DrawLimitCenter,
  radiusM: number,
): boolean {
  const corners: TileCorner[] = ["nw", "ne", "sw", "se"];
  return corners.every((corner) => {
    const { lat, lon } = tileCornerDegrees(level, x, y, corner);
    return !pointWithinRadius(lat, lon, center, radiusM);
  });
}

function setFrustumFarForDrawWindow(widget: CesiumWidget, radiusM: number): void {
  const frustum = widget.scene.camera.frustum as { far?: number };
  if (typeof frustum.far !== "number") return;
  const carto = widget.camera.positionCartographic;
  const cameraAltM =
    carto.height > 1 ? carto.height : KIOSK_OVERVIEW_CAMERA_ALTITUDE_M;
  const minFar = radiusM + cameraAltM + FRUSTUM_FAR_SLACK_M;
  frustum.far = Math.min(FRUSTUM_FAR_MAX_M, Math.max(frustum.far, minFar));
}

export type KioskDrawLimitController = {
  setDrawDistanceKm: (km: number) => void;
  setCenter: (center: DrawLimitCenter) => void;
  getRectangle: () => Rectangle;
  destroy: () => void;
};

export function attachKioskGlobeDrawLimit(
  widget: CesiumWidget,
  initialCenter: DrawLimitCenter,
  initialKm: number,
): KioskDrawLimitController {
  let radiusM = drawDistanceKmToMeters(initialKm);
  let center = { ...initialCenter };
  let limitRect = rectangleForRadiusMeters(center.lat, center.lon, radiusM);
  let debounceId: ReturnType<typeof setTimeout> | undefined;
  let destroyed = false;

  const applyVisualCull = () => {
    if (destroyed || widget.isDestroyed()) return;
    limitRect = rectangleForRadiusMeters(center.lat, center.lon, radiusM);
    const scene = widget.scene;
    scene.globe.cartographicLimitRectangle = Rectangle.clone(limitRect, new Rectangle());
    scene.fog.enabled = true;
    scene.fog.density = Math.max(1e-6, 2.2 / radiusM);
    scene.fog.minimumBrightness = 0.35;
    setFrustumFarForDrawWindow(widget, radiusM);
    scene.requestRender();
  };

  const queueApply = () => {
    if (debounceId !== undefined) clearTimeout(debounceId);
    debounceId = setTimeout(() => {
      debounceId = undefined;
      applyVisualCull();
    }, 120);
  };

  applyVisualCull();

  return {
    setDrawDistanceKm: (km) => {
      radiusM = drawDistanceKmToMeters(km);
      queueApply();
    },
    setCenter: (next) => {
      center = { ...next };
      if (debounceId !== undefined) clearTimeout(debounceId);
      debounceId = setTimeout(() => {
        debounceId = undefined;
        applyVisualCull();
      }, 1_000);
    },
    getRectangle: () => limitRect,
    destroy: () => {
      destroyed = true;
      if (debounceId !== undefined) clearTimeout(debounceId);
    },
  };
}

export function globeHazeBaseColor(): string {
  return HAZE_COLOR_HEX;
}