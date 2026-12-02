import {
  Cartesian3,
  Math as CesiumMath,
  Rectangle,
  type CesiumWidget,
  type TerrainProvider,
  type Request,
} from "cesium";
import { HAZE_COLOR_HEX } from "../viz/globeScene";
import { drawDistanceKmToMeters } from "./kioskDrawDistance";

export type DrawLimitCenter = { lat: number; lon: number };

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

/** Tile center within radius? (approximate for request filtering in e2e). */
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
  const c = Cartesian3.fromDegrees(center.lon, center.lat, 0);
  const p = Cartesian3.fromDegrees(lon, lat, 0);
  return Cartesian3.distance(c, p) <= radiusM * 1.05;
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
          if (!tileGeographicCenterInRadius(level, x, y, center, radiusM)) {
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

  const state = () => ({ center, radiusM });
  widget.terrainProvider = wrapTerrainWithDrawLimit(widget.terrainProvider, state);

  const imageryLayer = widget.imageryLayers.get(0);

  const applyVisualCull = () => {
    limitRect = rectangleForRadiusMeters(center.lat, center.lon, radiusM);
    const scene = widget.scene;
    scene.fog.enabled = true;
    scene.fog.density = Math.max(1e-6, 2.2 / radiusM);
    scene.fog.minimumBrightness = 0.35;
    scene.globe.baseColor = scene.globe.baseColor;
    const frustum = scene.camera.frustum as { far?: number };
    if (typeof frustum.far === "number") {
      frustum.far = Math.min(2_000_000, radiusM * 1.2);
    }
    if (imageryLayer) {
      // ImageryLayer.rectangle is getter-only; cull via internal _rectangle.
      (imageryLayer as unknown as { _rectangle: Rectangle })._rectangle = limitRect;
    }
    scene.requestRender();
  };

  applyVisualCull();

  return {
    setDrawDistanceKm: (km) => {
      radiusM = drawDistanceKmToMeters(km);
      applyVisualCull();
    },
    setCenter: (next) => {
      center = { ...next };
      applyVisualCull();
    },
    getRectangle: () => limitRect,
    destroy: () => {},
  };
}

export function globeHazeBaseColor(): string {
  return HAZE_COLOR_HEX;
}