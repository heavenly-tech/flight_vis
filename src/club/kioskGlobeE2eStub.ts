import { e2eGlobeHooksEnabled } from "../e2eGlobeHooks";
import { attachGestureFollowBreaker } from "../viz/touchGestures";
import type { RenderTrailItem } from "./liveTrail";
import {
  createKioskGlobeFollowController,
  type KioskGlobeFollowController,
} from "./kioskGlobeFollow";
import { kioskGlobeDataView } from "./kioskGlobeLogic";
import type { KioskGlobeAircraft, KioskGlobeSceneCallbacks, KioskGlobeSceneHandle } from "./kioskGlobeScene";
import type { KioskViewResult } from "./kioskMapView";

/** WebGL-free kiosk globe when `?kioskGlobeStub=1` or `window.__fvKioskGlobeStub` (tests only). */
export function createKioskGlobeE2eStub(
  container: HTMLElement,
  _creditsEl: HTMLElement,
  callbacks: KioskGlobeSceneCallbacks = {},
): KioskGlobeSceneHandle {
  container.setAttribute("data-map-renderer", "cesium");

  let lastAircraft: KioskGlobeAircraft[] = [];

  const followCtrl: KioskGlobeFollowController = createKioskGlobeFollowController({
    followIdleMs: callbacks.followIdleMs,
    onFollowPausedChange: (paused) => {
      callbacks.onFollowPausedChange?.(paused);
    },
  });
  followCtrl.attach(container);

  const detachGestures = attachGestureFollowBreaker(
    container,
    () => !followCtrl.isFollowPaused(),
    () => {
      followCtrl.pauseFollow();
    },
    () => followCtrl.noteInteraction(),
  );

  const onMapDblClick = (ev: MouseEvent) => {
    ev.preventDefault();
    followCtrl.pauseFollow();
  };
  container.addEventListener("dblclick", onMapDblClick);

  let drawDistanceKm = 20;

  if (e2eGlobeHooksEnabled()) {
    window.__fvKioskGlobe = {
      getRenderer: () => "cesium",
      getTerrainMode: () => "arcgis",
      getCameraPitchDeg: () => -40,
      getDrawDistanceKm: () => drawDistanceKm,
      pickAircraft: (tail: string) => {
        const ac = lastAircraft.find((a) => a.tail === tail);
        if (!ac) return false;
        callbacks.onAircraftPick?.(ac.focusKey);
        return true;
      },
      getView: () => container.getAttribute("data-view") ?? "unknown",
      get painted() {
        return true;
      },
    };
  }

  return {
    setDrawDistanceKm: (km: number) => {
      drawDistanceKm = km;
      container.dataset.drawDistanceKm = String(km);
    },
    sync: (input: {
      aircraft: KioskGlobeAircraft[];
      trails: RenderTrailItem[];
      base: { icao: string; lat: number; lon: number } | null;
      focusedKey: string | null;
      view: KioskViewResult;
    }) => {
      void input.trails;
      void input.base;
      lastAircraft = input.aircraft;
      container.setAttribute("data-view", kioskGlobeDataView(input.view));
      if (input.focusedKey) {
        const ac = input.aircraft.find((a) => a.focusKey === input.focusedKey);
        if (ac) container.setAttribute("data-focused-tail", ac.tail);
        else container.removeAttribute("data-focused-tail");
      } else {
        container.removeAttribute("data-focused-tail");
      }
    },
    resumeFollow: () => {
      followCtrl.resumeFollow();
    },
    isFollowPaused: () => followCtrl.isFollowPaused(),
    resize: () => {},
    destroy: () => {
      container.removeEventListener("dblclick", onMapDblClick);
      detachGestures();
      followCtrl.detach();
      if (e2eGlobeHooksEnabled()) {
        delete window.__fvKioskGlobe;
      }
    },
  };
}