import {
  BoundingSphere,
  Cartesian2,
  Cartesian3,
  Color,
  ConstantPositionProperty,
  ConstantProperty,
  Entity,
  HeadingPitchRange,
  HeightReference,
  HorizontalOrigin,
  LabelStyle,
  ColorGeometryInstanceAttribute,
  Math as CesiumMath,
  Matrix4,
  PointGraphics,
  PolylineColorAppearance,
  PolylineGeometry,
  Primitive,
  ScreenSpaceEventHandler,
  ScreenSpaceEventType,
  VerticalOrigin,
  GeometryInstance,
} from "cesium";
import { e2eGlobeHooksEnabled } from "../e2eGlobeHooks";
import { mountCopernicusDemCredit } from "../viz/copernicusCredit";
import { createGlobeScene, ESRI_CREDIT_TEXT, type GlobeTerrainMode } from "../viz/globeScene";
import {
  configureMobileTouchControls,
  formatAircraftLabelText,
  mslPointToEllipsoidAlt,
} from "../viz/multiScene";
import { attachGestureFollowBreaker } from "../viz/touchGestures";
import type { RenderTrailItem } from "./liveTrail";
import { parseTailSource, type TailSource } from "./tileMapRenderer";
import {
  createKioskGlobeFollowController,
  type KioskGlobeFollowController,
} from "./kioskGlobeFollow";
import {
  KIOSK_GLOBE_FOLLOW_IDLE_MS,
  kioskGlobeDataView,
  resolveKioskGlobeCameraTarget,
} from "./kioskGlobeLogic";
import { attachKioskGlobeDrawLimit, type KioskDrawLimitController } from "./kioskGlobeDrawLimit";
import { clampKioskDrawDistanceKm, KIOSK_DRAW_DISTANCE_KM_DEFAULT } from "./kioskDrawDistance";
import type { KioskViewResult } from "./kioskMapView";

export { KIOSK_GLOBE_FOLLOW_IDLE_MS };

const FOLLOW_PITCH_RAD = CesiumMath.toRadians(-40);
/** Wider overview so club base and surrounding relief read like prod kiosk TV. */
const BASE_RANGE_M = 24_000;
const FOCUS_RANGE_M = 4_200;
const OVERVIEW_MIN_RANGE_M = 20_000;

export type KioskGlobeAircraft = {
  focusKey: string;
  tail: string;
  lat: number;
  lon: number;
  alt?: number | null;
  tailSource?: TailSource;
  nonClub?: boolean;
  otherClub?: boolean;
};

export type KioskGlobeSceneCallbacks = {
  onAircraftPick?: (focusKey: string) => void;
  onBasePick?: () => void;
  onFollowPausedChange?: (paused: boolean) => void;
  followIdleMs?: number;
};

export type KioskGlobeSceneHandle = {
  setDrawDistanceKm: (km: number) => void;
  sync: (input: {
    aircraft: KioskGlobeAircraft[];
    trails: RenderTrailItem[];
    base: { icao: string; lat: number; lon: number } | null;
    focusedKey: string | null;
    view: KioskViewResult;
  }) => void;
  resumeFollow: () => void;
  isFollowPaused: () => boolean;
  resize: () => void;
  destroy: () => void;
};

export type FvKioskGlobeE2e = {
  getRenderer: () => "cesium";
  getTerrainMode?: () => GlobeTerrainMode;
  getCameraPitchDeg?: () => number;
  getDrawDistanceKm?: () => number;
  getTilesLoaded?: () => boolean;
  requestRender?: () => void;
  pickAircraft: (tail: string) => boolean;
  getView: () => string;
  painted: boolean;
};

declare global {
  interface Window {
    __fvKioskGlobe?: FvKioskGlobeE2e;
  }
}

function tailSourceBridge(src?: TailSource): "club" | "pilot" {
  if (src === "pilot") return "pilot";
  return "club";
}

function altToCartesian(lat: number, lon: number, alt?: number | null): Cartesian3 {
  const h = mslPointToEllipsoidAlt(lat, lon, alt ?? null);
  return Cartesian3.fromDegrees(lon, lat, h);
}

export async function createKioskGlobeScene(
  container: HTMLElement,
  creditsEl: HTMLElement,
  callbacks: KioskGlobeSceneCallbacks = {},
): Promise<KioskGlobeSceneHandle> {
  container.setAttribute("data-map-renderer", "cesium");
  container.dataset.autoCenterLat = "";
  container.dataset.autoCenterLon = "";
  container.dataset.autoZoom = "";

  let destroyed = false;
  let painted = false;

  const globe = await createGlobeScene(container, {
    creditContainer: creditsEl,
    msaaSamples: 1,
    maxResolutionScale: 1.5,
    maximumRequestsPerServer: 6,
    tileCacheSize: 192,
    terrain: "default",
    terrainMaximumScreenSpaceError: 2,
    depthTestAgainstTerrain: true,
    onPostRender: () => {
      painted = true;
    },
  });

  const widget = globe.widget;
  configureMobileTouchControls(widget.scene.screenSpaceCameraController);

  let drawLimitKm = KIOSK_DRAW_DISTANCE_KM_DEFAULT;
  let drawLimitCtrl: KioskDrawLimitController | null = null;
  const defaultCenter = { lat: -33.456, lon: -70.548 };
  drawLimitCtrl = attachKioskGlobeDrawLimit(widget, defaultCenter, drawLimitKm);
  container.dataset.drawDistanceKm = String(drawLimitKm);

  let followingAircraft = false;
  let followFocusKey: string | null = null;
  let baseEntity: Entity | null = null;
  const aircraftEntities = new Map<string, Entity>();
  const trailPrimitives = new Map<string, Primitive>();
  let lastView: KioskViewResult | null = null;
  let lastFocusedKey: string | null = null;
  let lastAircraft: KioskGlobeAircraft[] = [];
  let lastBase: { icao: string; lat: number; lon: number } | null = null;
  let lastCameraSyncKey: string | null = null;

  const cameraSyncKey = (
    view: KioskViewResult,
    focusedKey: string | null,
    base: { lat: number; lon: number } | null,
    aircraft: KioskGlobeAircraft[],
  ): string => {
    const target = resolveKioskGlobeCameraTarget({
      focusedKey,
      base,
      aircraft: aircraft.map((a) => ({ focusKey: a.focusKey, lat: a.lat, lon: a.lon })),
    });
    return JSON.stringify({ viewType: view.viewType, focusedKey, target });
  };

  const unlockCamera = () => {
    widget.camera.lookAtTransform(Matrix4.IDENTITY);
  };

  const lookAtTarget = (pos: Cartesian3, rangeM: number, heading = 0) => {
    widget.camera.lookAt(
      pos,
      new HeadingPitchRange(heading, FOLLOW_PITCH_RAD, rangeM),
    );
    globe.requestRender();
  };

  const flyToTarget = (pos: Cartesian3, rangeM: number) => {
    unlockCamera();
    widget.camera.flyToBoundingSphere(new BoundingSphere(pos, 400), {
      offset: new HeadingPitchRange(0, FOLLOW_PITCH_RAD, rangeM),
      duration: 0.85,
    });
    globe.requestRender();
  };

  function removeTrail(id: string): void {
    const prim = trailPrimitives.get(id);
    if (prim) {
      widget.scene.primitives.remove(prim);
      trailPrimitives.delete(id);
    }
  }

  function upsertTrail(item: RenderTrailItem): void {
    if (item.points.length < 2) {
      removeTrail(item.flightId || item.tail);
      return;
    }
    const positions = item.points.map((p) => altToCartesian(p[1], p[2], 0));
    const color = Color.fromBytes(item.rgb[0], item.rgb[1], item.rgb[2], 220);
    removeTrail(item.flightId || item.tail);
    const primitive = widget.scene.primitives.add(
      new Primitive({
        geometryInstances: new GeometryInstance({
          geometry: new PolylineGeometry({
            positions,
            width: 4,
            vertexFormat: PolylineColorAppearance.VERTEX_FORMAT,
          }),
          attributes: {
            color: ColorGeometryInstanceAttribute.fromColor(color),
          },
        }),
        appearance: new PolylineColorAppearance({ translucent: true }),
        asynchronous: false,
      }),
    );
    trailPrimitives.set(item.flightId || item.tail, primitive);
  }

  function clearAircraftNotIn(keys: Set<string>): void {
    for (const [key, ent] of aircraftEntities.entries()) {
      if (!keys.has(key)) {
        widget.entities.remove(ent);
        aircraftEntities.delete(key);
      }
    }
  }

  function upsertAircraft(ac: KioskGlobeAircraft, isFocused: boolean): void {
    const pos = altToCartesian(ac.lat, ac.lon, ac.alt);
    const tailSource = parseTailSource(ac.tailSource);
    const label = formatAircraftLabelText(ac.tail, tailSourceBridge(tailSource));
    let ent = aircraftEntities.get(ac.focusKey);
    if (!ent) {
      ent = widget.entities.add({
        id: `kiosk-ac-${ac.focusKey}`,
        position: pos,
        point: new PointGraphics({
          pixelSize: isFocused ? 14 : 11,
          color: isFocused ? Color.fromCssColorString("#0284c7") : Color.fromCssColorString("#ff5500"),
          outlineColor: Color.WHITE,
          outlineWidth: 2,
          heightReference: HeightReference.NONE,
        }),
        label: {
          text: label,
          font: "700 13px Outfit, system-ui, sans-serif",
          fillColor: Color.WHITE,
          backgroundColor: Color.fromCssColorString("rgba(11, 15, 20, 0.86)"),
          showBackground: true,
          style: LabelStyle.FILL,
          horizontalOrigin: HorizontalOrigin.CENTER,
          verticalOrigin: VerticalOrigin.BOTTOM,
          pixelOffset: new Cartesian2(0, -14),
          disableDepthTestDistance: Number.POSITIVE_INFINITY,
        },
      });
      ent.kioskFocusKey = ac.focusKey;
      ent.kioskTail = ac.tail;
      aircraftEntities.set(ac.focusKey, ent);
    } else {
      ent.position = new ConstantPositionProperty(pos);
      if (ent.point) {
        ent.point.pixelSize = new ConstantProperty(isFocused ? 14 : 11);
        ent.point.color = new ConstantProperty(
          isFocused ? Color.fromCssColorString("#0284c7") : Color.fromCssColorString("#ff5500"),
        );
      }
      if (ent.label) {
        ent.label.text = new ConstantProperty(label);
      }
    }
  }

  function upsertBase(base: { icao: string; lat: number; lon: number }): void {
    const pos = altToCartesian(base.lat, base.lon, 0);
    if (!baseEntity) {
      baseEntity = widget.entities.add({
        id: "kiosk-base",
        position: pos,
        point: new PointGraphics({
          pixelSize: 16,
          color: Color.fromCssColorString("#22c55e"),
          outlineColor: Color.WHITE,
          outlineWidth: 2,
          heightReference: HeightReference.CLAMP_TO_GROUND,
        }),
        label: {
          text: base.icao,
          font: "700 11px Outfit, system-ui, sans-serif",
          fillColor: Color.fromCssColorString("#052e16"),
          backgroundColor: Color.fromCssColorString("#22c55e"),
          showBackground: true,
          style: LabelStyle.FILL,
          horizontalOrigin: HorizontalOrigin.CENTER,
          verticalOrigin: VerticalOrigin.CENTER,
          disableDepthTestDistance: Number.POSITIVE_INFINITY,
        },
      });
      baseEntity.kioskBase = true;
    } else {
      baseEntity.position = new ConstantPositionProperty(pos);
      if (baseEntity.label) {
        baseEntity.label.text = new ConstantProperty(base.icao);
      }
    }
  }

  function syncAttributes(view: KioskViewResult | null, focusedKey: string | null): void {
    container.setAttribute("data-view", kioskGlobeDataView(view));
    if (focusedKey) {
      const ac = lastAircraft.find((a) => a.focusKey === focusedKey);
      if (ac) {
        container.setAttribute("data-focused-tail", ac.tail);
      } else {
        container.removeAttribute("data-focused-tail");
      }
    } else {
      container.removeAttribute("data-focused-tail");
    }
  }

  function applyDrawLimitFromBase(base: { lat: number; lon: number } | null): void {
    if (base) {
      drawLimitCtrl?.setCenter({ lat: base.lat, lon: base.lon });
    }
  }

  function applyCamera(
    view: KioskViewResult,
    aircraft: KioskGlobeAircraft[],
    base: { lat: number; lon: number } | null,
    focusedKey: string | null,
  ): void {
    if (followCtrl.isFollowPaused()) return;
    applyDrawLimitFromBase(base);

    const target = resolveKioskGlobeCameraTarget({
      focusedKey,
      base,
      aircraft: aircraft.map((a) => ({ focusKey: a.focusKey, lat: a.lat, lon: a.lon })),
    });

    if (view.viewType === "focus" && focusedKey) {
      const ac = aircraft.find((a) => a.focusKey === focusedKey);
      if (ac) {
        followingAircraft = true;
        followFocusKey = focusedKey;
        const pos = altToCartesian(ac.lat, ac.lon, ac.alt);
        lookAtTarget(pos, FOCUS_RANGE_M);
        return;
      }
    }

    followingAircraft = false;
    followFocusKey = null;

    if (view.viewType === "flights" || target?.kind === "overview") {
      const positions = aircraft.map((a) => altToCartesian(a.lat, a.lon, a.alt));
      if (base) positions.push(altToCartesian(base.lat, base.lon, 0));
      if (positions.length === 0) return;
      if (positions.length === 1) {
        flyToTarget(positions[0], BASE_RANGE_M);
        return;
      }
      const sphere = BoundingSphere.fromPoints(positions);
      const range = Math.max(sphere.radius * 2.4, OVERVIEW_MIN_RANGE_M);
      unlockCamera();
      widget.camera.flyToBoundingSphere(sphere, {
        offset: new HeadingPitchRange(0, FOLLOW_PITCH_RAD, range),
        duration: 0.9,
      });
      globe.requestRender();
      return;
    }

    if (target?.kind === "base") {
      flyToTarget(altToCartesian(target.lat, target.lon, 0), BASE_RANGE_M);
    } else if (base) {
      flyToTarget(altToCartesian(base.lat, base.lon, 0), BASE_RANGE_M);
    }
  }

  const followCtrl: KioskGlobeFollowController = createKioskGlobeFollowController({
    followIdleMs: callbacks.followIdleMs,
    onFollowPausedChange: (paused) => {
      callbacks.onFollowPausedChange?.(paused);
      if (!paused && lastView) {
        followingAircraft = false;
        followFocusKey = null;
        unlockCamera();
        lastCameraSyncKey = null;
        applyCamera(
          lastView,
          lastAircraft,
          lastBase ? { lat: lastBase.lat, lon: lastBase.lon } : null,
          lastFocusedKey,
        );
        lastCameraSyncKey = cameraSyncKey(
          lastView,
          lastFocusedKey,
          lastBase ? { lat: lastBase.lat, lon: lastBase.lon } : null,
          lastAircraft,
        );
      }
    },
    onIdleResume: () => {
      if (lastView) {
        lastCameraSyncKey = null;
        applyCamera(
          lastView,
          lastAircraft,
          lastBase ? { lat: lastBase.lat, lon: lastBase.lon } : null,
          lastFocusedKey,
        );
        lastCameraSyncKey = cameraSyncKey(
          lastView,
          lastFocusedKey,
          lastBase ? { lat: lastBase.lat, lon: lastBase.lon } : null,
          lastAircraft,
        );
      }
    },
  });
  followCtrl.attach(container);

  const breakFollowByGesture = () => {
    if (!followingAircraft && !followFocusKey) {
      followCtrl.pauseFollow();
      return;
    }
    followingAircraft = false;
    followFocusKey = null;
    followCtrl.pauseFollow();
    unlockCamera();
    globe.requestRender();
  };

  const detachGestures = attachGestureFollowBreaker(
    container,
    () => followingAircraft || followFocusKey !== null || !followCtrl.isFollowPaused(),
    breakFollowByGesture,
    () => followCtrl.noteInteraction(),
  );

  const onDblClick = () => {
    followCtrl.noteInteraction();
    breakFollowByGesture();
  };
  container.addEventListener("dblclick", onDblClick);

  const pickHandler = new ScreenSpaceEventHandler(widget.scene.canvas);
  pickHandler.setInputAction((movement: { position: Cartesian2 }) => {
    const picked = widget.scene.pick(movement.position);
    const ent = picked?.id as Entity | undefined;
    if (!ent) return;
    if (ent.kioskBase) {
      callbacks.onBasePick?.();
      followCtrl.resumeFollow();
      return;
    }
  if (typeof ent.kioskFocusKey === "string") {
      callbacks.onAircraftPick?.(ent.kioskFocusKey);
    }
  }, ScreenSpaceEventType.LEFT_CLICK);

  creditsEl.textContent = ESRI_CREDIT_TEXT;
  mountCopernicusDemCredit(creditsEl);

  if (e2eGlobeHooksEnabled()) {
    window.__fvKioskGlobe = {
      getRenderer: () => "cesium",
      getTerrainMode: () => globe.getTerrainMode(),
      getCameraPitchDeg: () => CesiumMath.toDegrees(widget.camera.pitch),
      getDrawDistanceKm: () => drawLimitKm,
      getTilesLoaded: () => widget.scene.globe.tilesLoaded,
      requestRender: () => globe.requestRender(),
      pickAircraft: (tail: string) => {
        const ac = lastAircraft.find((a) => a.tail === tail);
        if (!ac) return false;
        callbacks.onAircraftPick?.(ac.focusKey);
        return true;
      },
      getView: () => container.getAttribute("data-view") ?? "unknown",
      get painted() {
        return painted;
      },
    };
  }

  return {
    setDrawDistanceKm: (km: number) => {
      drawLimitKm = clampKioskDrawDistanceKm(km);
      drawLimitCtrl?.setDrawDistanceKm(drawLimitKm);
      container.dataset.drawDistanceKm = String(drawLimitKm);
      globe.requestRender();
    },
    sync: (input) => {
      if (destroyed) return;
      lastView = input.view;
      lastFocusedKey = input.focusedKey;
      lastAircraft = input.aircraft;
      lastBase = input.base;

      syncAttributes(input.view, input.focusedKey);

      const alive = new Set(input.aircraft.map((a) => a.focusKey));
      clearAircraftNotIn(alive);
      for (const ac of input.aircraft) {
        upsertAircraft(ac, input.focusedKey === ac.focusKey);
      }

      if (input.base) {
        upsertBase(input.base);
      }

      const trailKeys = new Set<string>();
      for (const item of input.trails) {
        const key = item.flightId || item.tail;
        trailKeys.add(key);
        upsertTrail(item);
      }
      for (const key of [...trailPrimitives.keys()]) {
        if (!trailKeys.has(key)) removeTrail(key);
      }

      const syncKey = cameraSyncKey(
        input.view,
        input.focusedKey,
        input.base,
        input.aircraft,
      );

      if (input.focusedKey && !followCtrl.isFollowPaused()) {
        const ac = input.aircraft.find((a) => a.focusKey === input.focusedKey);
        if (ac) {
          followingAircraft = true;
          followFocusKey = input.focusedKey;
          lookAtTarget(altToCartesian(ac.lat, ac.lon, ac.alt), FOCUS_RANGE_M);
          lastCameraSyncKey = syncKey;
        } else if (syncKey !== lastCameraSyncKey) {
          lastCameraSyncKey = syncKey;
          applyCamera(input.view, input.aircraft, input.base, input.focusedKey);
        }
      } else if (!followCtrl.isFollowPaused() && syncKey !== lastCameraSyncKey) {
        lastCameraSyncKey = syncKey;
        applyCamera(input.view, input.aircraft, input.base, input.focusedKey);
      }

      globe.requestRender();
    },
    resumeFollow: () => {
      followCtrl.resumeFollow();
    },
    isFollowPaused: () => followCtrl.isFollowPaused(),
    resize: () => globe.resize(),
    destroy: () => {
      destroyed = true;
      pickHandler.destroy();
      detachGestures();
      container.removeEventListener("dblclick", onDblClick);
      drawLimitCtrl?.destroy();
      drawLimitCtrl = null;
      followCtrl.detach();
      for (const key of [...trailPrimitives.keys()]) removeTrail(key);
      for (const ent of aircraftEntities.values()) widget.entities.remove(ent);
      aircraftEntities.clear();
      if (baseEntity) {
        widget.entities.remove(baseEntity);
        baseEntity = null;
      }
      globe.destroy();
      if (e2eGlobeHooksEnabled()) {
        delete window.__fvKioskGlobe;
      }
    },
  };
}

declare module "cesium" {
  interface Entity {
    kioskFocusKey?: string;
    kioskTail?: string;
    kioskBase?: boolean;
  }
}
