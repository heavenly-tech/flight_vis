import {
  Cartesian3,
  ImageryLayer,
  Math as CesiumMath,
  Rectangle,
  UrlTemplateImageryProvider,
  type CesiumWidget,
  type TerrainProvider,
  type Request,
} from "cesium";
import { ESRI_CREDIT_TEXT, ESRI_IMAGERY_URL, HAZE_COLOR_HEX } from "../viz/globeScene";
import { drawDistanceKmToMeters } from "./kioskDrawDistance";

export type DrawLimitCenter = { lat: number; lon: number };

/** Below this LOD the globe needs world-spanning terrain pyramids; cull only finer tiles. */
const TERRAIN_DRAW_CULL_MIN_LEVEL = 8;

/** Overview / follow camera range (m); keep far plane beyond this plus draw window. */
const KIOSK_OVERVIEW_CAMERA_ALTITUDE_M = 24_000;
const FRUSTUM_FAR_MAX_M = 2_000_000;
const FRUSTUM_FAR_SLACK_M = 8_000;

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
  const tiles = 2 ** level;
  const dx = corner === "ne" || corner === "se" ? 1 : 0;
  const dy = corner === "sw" || corner === "se" ? 1 : 0;
  const lon = ((x + dx) / tiles) * 360 - 180;
  const latRad = Math.PI * (1 - (2 * (y + dy)) / tiles);
  const lat = CesiumMath.toDegrees(latRad);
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

/** Tile center within radius? (approximate for tests). */
export function tileGeographicCenterInRadius(
  level: number,
  x: number,
  y: number,
  center: DrawLimitCenter,
  radiusM: number,
): boolean {
  const tiles = 2 ** level;
  const lon = ((x + 0.5) / tiles) * 360 - 180;
  const latRad = Math.PI * (1 - (2 * (y + 0.5)) / tiles);
  const lat = CesiumMath.toDegrees(latRad);
  return pointWithinRadius(lat, lon, center, radiusM);
}

export function wrapTerrainWithDrawLimit(
  provider: TerrainProvider,
  getState: () => { center: DrawLimitCenter; radiusM: number },
): TerrainProvider {
  return new Proxy(provider, {
    get(target, prop, receiver) {
      if (prop === "requestTileGeometry") {
        return (x: number, y: number, level: number, request?: Request) => {
          const { center, radiusM } = getState();
          if (
            level >= TERRAIN_DRAW_CULL_MIN_LEVEL &&
            tileFullyOutsideRadius(level, x, y, center, radiusM)
          ) {
            return undefined;
          }
          return target.requestTileGeometry(x, y, level, request);
        };
      }
      const v = Reflect.get(target, prop, receiver);
      return typeof v === "function" ? v.bind(target) : v;
    },
  });
}

function rectanglesNear(a: Rectangle, b: Rectangle, eps = 5e-5): boolean {
  return (
    Math.abs(a.west - b.west) < eps &&
    Math.abs(a.east - b.east) < eps &&
    Math.abs(a.north - b.north) < eps &&
    Math.abs(a.south - b.south) < eps
  );
}

function replaceImageryLayer(widget: CesiumWidget, limitRect: Rectangle): void {
  const layers = widget.imageryLayers;
  const existing = layers.get(0);
  const provider = new UrlTemplateImageryProvider({
    url: ESRI_IMAGERY_URL,
    credit: ESRI_CREDIT_TEXT,
    maximumLevel: 18,
    rectangle: limitRect,
  });
  const layer = new ImageryLayer(provider, { rectangle: limitRect });
  layers.add(layer);
  if (!existing) return;
  const dropOld = () => {
    if (widget.isDestroyed()) return;
    if (layers.contains(existing)) layers.remove(existing, true);
    widget.scene.requestRender();
  };
  if (layer.ready) dropOld();
  else layer.readyEvent.addEventListener(dropOld);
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
  let imageryCullingActive = false;
  let lastImageryCullRect: Rectangle | null = null;

  const state = () => ({ center, radiusM });
  let terrainWrapped = false;
  const ensureTerrainWrapped = () => {
    if (terrainWrapped || widget.isDestroyed()) return;
    const inner = widget.terrainProvider;
    if (inner && !(inner as unknown as { __kioskDrawLimit?: boolean }).__kioskDrawLimit) {
      const wrapped = wrapTerrainWithDrawLimit(inner, state);
      (wrapped as unknown as { __kioskDrawLimit?: boolean }).__kioskDrawLimit = true;
      widget.terrainProvider = wrapped;
      terrainWrapped = true;
    }
  };

  const applyVisualCull = (withImagery: boolean) => {
    if (destroyed || widget.isDestroyed()) return;
    limitRect = rectangleForRadiusMeters(center.lat, center.lon, radiusM);
    const scene = widget.scene;
    scene.fog.enabled = true;
    scene.fog.density = Math.max(1e-6, 2.2 / radiusM);
    scene.fog.minimumBrightness = 0.35;
    if (withImagery) {
      if (!lastImageryCullRect || !rectanglesNear(lastImageryCullRect, limitRect)) {
        replaceImageryLayer(widget, limitRect);
        lastImageryCullRect = Rectangle.clone(limitRect, new Rectangle());
      }
      imageryCullingActive = true;
    }
    setFrustumFarForDrawWindow(widget, radiusM);
    scene.requestRender();
  };

  const queueApply = (withImagery: boolean) => {
    if (debounceId !== undefined) clearTimeout(debounceId);
    debounceId = setTimeout(() => {
      debounceId = undefined;
      applyVisualCull(withImagery);
    }, 120);
  };

  ensureTerrainWrapped();
  // Fog/frustum only until the kiosk camera is anchored on the club base (no imagery cull yet).
  applyVisualCull(false);

  return {
    setDrawDistanceKm: (km) => {
      radiusM = drawDistanceKmToMeters(km);
      if (imageryCullingActive) queueApply(true);
      else applyVisualCull(false);
    },
    setCenter: (next) => {
      center = { ...next };
      if (!imageryCullingActive) {
        if (debounceId !== undefined) clearTimeout(debounceId);
        debounceId = setTimeout(() => {
          debounceId = undefined;
          applyVisualCull(true);
        }, 1_000);
        return;
      }
      queueApply(true);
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