import { latToTileY, lonToTileX, tileXToLon, tileYToLat } from "./kioskMapView";

const TILE_SIZE = 256;
const MIN_ZOOM = 3;
const MAX_ZOOM = 15;
const DOUBLE_TAP_MS = 320;
const DOUBLE_TAP_MAX_DIST_PX = 24;
const TAP_MAX_MOVE_PX = 8;

/** Idle time before auto-follow resumes on the unattended kiosk display. */
export const KIOSK_MAP_FOLLOW_IDLE_MS = 60_000;

export type ManualMapView = {
  centerLat: number;
  centerLon: number;
  zoom: number;
};

export type KioskMapPanOptions = {
  /** Override idle ms (tests). */
  followIdleMs?: number;
  onFollowPausedChange?: (paused: boolean) => void;
  onManualViewChange?: (view: ManualMapView | null) => void;
};

export type KioskMapPanController = {
  isFollowPaused: () => boolean;
  getManualView: () => ManualMapView | null;
  resumeFollow: () => void;
  noteMapInteraction: () => void;
  bind: (container: HTMLElement) => void;
  unbind: () => void;
  setFollowIdleMs: (ms: number) => void;
};

function clampZoomLevel(zoom: number): number {
  return Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, zoom));
}

function panByPixels(
  centerLat: number,
  centerLon: number,
  zoom: number,
  dx: number,
  dy: number,
): { centerLat: number; centerLon: number } {
  const cx = lonToTileX(centerLon, zoom);
  const cy = latToTileY(centerLat, zoom);
  const nx = tileXToLon(cx - dx / TILE_SIZE, zoom);
  const ny = tileYToLat(cy - dy / TILE_SIZE, zoom);
  return { centerLat: ny, centerLon: nx };
}

function localPoint(container: HTMLElement, clientX: number, clientY: number): { x: number; y: number } {
  const r = container.getBoundingClientRect();
  return { x: clientX - r.left, y: clientY - r.top };
}

function mapSize(container: HTMLElement): { w: number; h: number } {
  const r = container.getBoundingClientRect();
  return {
    w: r.width > 0 ? r.width : container.clientWidth || 1,
    h: r.height > 0 ? r.height : container.clientHeight || 1,
  };
}

/** Zoom in one level while keeping the geographic point under (localX, localY) fixed. */
function zoomInAtLocalPoint(
  view: ManualMapView,
  localX: number,
  localY: number,
  mapPx: { w: number; h: number },
): ManualMapView {
  const nextZoom = clampZoomLevel(view.zoom + 1);
  if (nextZoom === view.zoom) return view;
  const centerX = lonToTileX(view.centerLon, view.zoom);
  const centerY = latToTileY(view.centerLat, view.zoom);
  const tileX = centerX + (localX - mapPx.w / 2) / TILE_SIZE;
  const tileY = centerY + (localY - mapPx.h / 2) / TILE_SIZE;
  const pivotLon = tileXToLon(tileX, view.zoom);
  const pivotLat = tileYToLat(tileY, view.zoom);
  const px = lonToTileX(pivotLon, nextZoom);
  const py = latToTileY(pivotLat, nextZoom);
  const newCenterX = px - (localX - mapPx.w / 2) / TILE_SIZE;
  const newCenterY = py - (localY - mapPx.h / 2) / TILE_SIZE;
  return {
    centerLat: tileYToLat(newCenterY, nextZoom),
    centerLon: tileXToLon(newCenterX, nextZoom),
    zoom: nextZoom,
  };
}

function isMapPanTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest("button, a, input, select, textarea, [data-no-map-pan]")) {
    return false;
  }
  return Boolean(target.closest("[data-testid='kiosk-map']"));
}

export function createKioskMapPanController(
  opts: KioskMapPanOptions = {},
): KioskMapPanController {
  let followPaused = false;
  let manual: ManualMapView | null = null;
  let container: HTMLElement | null = null;
  let idleTimer: number | undefined;
  let followIdleMs = opts.followIdleMs ?? KIOSK_MAP_FOLLOW_IDLE_MS;

  let panMode = false;
  let panPointerId: number | null = null;
  let panStartX = 0;
  let panStartY = 0;
  let panStartView: ManualMapView | null = null;

  let pinchPointers = new Map<number, { x: number; y: number }>();
  let pinchStartDistance = 0;
  let pinchStartZoom = 0;

  let lastTapAt = 0;
  let lastTapX = 0;
  let lastTapY = 0;
  let panMovedPx = 0;

  const syncPaused = () => {
    opts.onFollowPausedChange?.(followPaused);
    container?.setAttribute("data-follow-paused", followPaused ? "true" : "false");
  };

  const clearIdleTimer = () => {
    window.clearTimeout(idleTimer);
    idleTimer = undefined;
  };

  const scheduleIdleResume = () => {
    clearIdleTimer();
    if (!followPaused) return;
    idleTimer = window.setTimeout(() => {
      resumeFollow();
    }, followIdleMs);
  };

  const emitManual = () => {
    opts.onManualViewChange?.(manual);
  };

  const pauseFollow = (seed?: ManualMapView) => {
    if (!followPaused) {
      followPaused = true;
      syncPaused();
    }
    if (seed) {
      manual = { ...seed };
      emitManual();
    }
    scheduleIdleResume();
  };

  const resumeFollow = () => {
    clearIdleTimer();
    const wasPaused = followPaused;
    followPaused = false;
    manual = null;
    syncPaused();
    emitManual();
    if (wasPaused) opts.onFollowPausedChange?.(false);
  };

  const ensureManualFromAuto = (auto: ManualMapView) => {
    if (!manual) manual = { ...auto };
    return manual;
  };

  const applyDoubleTapZoom = (clientX: number, clientY: number) => {
    if (!container) return;
    const auto = readAutoViewFromContainer();
    if (!auto) return;
    const mapPx = mapSize(container);
    const pt = localPoint(container, clientX, clientY);
    const view = ensureManualFromAuto(manual ?? auto);
    const next = zoomInAtLocalPoint(view, pt.x, pt.y, mapPx);
    pauseFollow(next);
    manual = next;
    emitManual();
    scheduleIdleResume();
  };

  const tryDoubleTap = (clientX: number, clientY: number) => {
    if (!container) return;
    const pt = localPoint(container, clientX, clientY);
    const now = Date.now();
    if (
      now - lastTapAt <= DOUBLE_TAP_MS &&
      Math.hypot(pt.x - lastTapX, pt.y - lastTapY) <= DOUBLE_TAP_MAX_DIST_PX
    ) {
      lastTapAt = 0;
      applyDoubleTapZoom(clientX, clientY);
      return;
    }
    lastTapAt = now;
    lastTapX = pt.x;
    lastTapY = pt.y;
  };

  const onDblClick = (ev: MouseEvent) => {
    if (!container || !isMapPanTarget(ev.target)) return;
    ev.preventDefault();
    applyDoubleTapZoom(ev.clientX, ev.clientY);
  };

  const onWheel = (ev: WheelEvent) => {
    if (!container || !isMapPanTarget(ev.target)) return;
    ev.preventDefault();
    const auto = readAutoViewFromContainer();
    if (!auto) return;
    const view = ensureManualFromAuto(auto);
    pauseFollow(view);
    const delta = ev.deltaY > 0 ? -0.25 : 0.25;
    view.zoom = clampZoomLevel(view.zoom + delta);
    manual = view;
    emitManual();
    scheduleIdleResume();
  };

  function readAutoViewFromContainer(): ManualMapView | null {
    if (!container) return null;
    const lat = Number(container.dataset.autoCenterLat);
    const lon = Number(container.dataset.autoCenterLon);
    const zoom = Number(container.dataset.autoZoom);
    if (!Number.isFinite(lat) || !Number.isFinite(lon) || !Number.isFinite(zoom)) {
      return null;
    }
    return { centerLat: lat, centerLon: lon, zoom };
  }

  const onPointerDown = (ev: PointerEvent) => {
    if (!container || !isMapPanTarget(ev.target)) return;
    if (ev.pointerType === "mouse" && ev.button !== 0) return;

    const auto = readAutoViewFromContainer();
    if (!auto) return;

    if (ev.pointerType === "touch") {
      pinchPointers.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
      if (pinchPointers.size === 2) {
        const pts = [...pinchPointers.values()];
        pinchStartDistance = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
        const view = ensureManualFromAuto(auto);
        pinchStartZoom = view.zoom;
        pauseFollow(view);
        ev.preventDefault();
        return;
      }
    }

    if (pinchPointers.size >= 2) return;

    panMode = true;
    panMovedPx = 0;
    panPointerId = ev.pointerId;
    panStartX = ev.clientX;
    panStartY = ev.clientY;
    const view = ensureManualFromAuto(auto);
    panStartView = { ...view };
    pauseFollow(view);
    container.setPointerCapture(ev.pointerId);
    ev.preventDefault();
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (!container) return;

    if (pinchPointers.has(ev.pointerId)) {
      pinchPointers.set(ev.pointerId, { x: ev.clientX, y: ev.clientY });
    }

    if (pinchPointers.size >= 2 && manual) {
      const pts = [...pinchPointers.values()];
      const dist = Math.hypot(pts[0].x - pts[1].x, pts[0].y - pts[1].y);
      if (pinchStartDistance > 0) {
        const ratio = dist / pinchStartDistance;
        manual.zoom = clampZoomLevel(pinchStartZoom + Math.log2(ratio));
        emitManual();
        scheduleIdleResume();
      }
      return;
    }

    if (!panMode || panPointerId !== ev.pointerId || !panStartView) return;
    const dx = ev.clientX - panStartX;
    const dy = ev.clientY - panStartY;
    panMovedPx = Math.max(panMovedPx, Math.hypot(dx, dy));
    const moved = panByPixels(
      panStartView.centerLat,
      panStartView.centerLon,
      panStartView.zoom,
      dx,
      dy,
    );
    manual = {
      centerLat: moved.centerLat,
      centerLon: moved.centerLon,
      zoom: panStartView.zoom,
    };
    emitManual();
    scheduleIdleResume();
  };

  const endPan = (ev: PointerEvent) => {
    const wasPanPointer = panPointerId === ev.pointerId;
    const smallTap =
      wasPanPointer && panMovedPx <= TAP_MAX_MOVE_PX && ev.pointerType === "touch";
    pinchPointers.delete(ev.pointerId);
    if (wasPanPointer) {
      panMode = false;
      panPointerId = null;
      panStartView = null;
      try {
        container?.releasePointerCapture(ev.pointerId);
      } catch {
        /* ignore */
      }
    }
    if (pinchPointers.size < 2) {
      pinchStartDistance = 0;
    }
    if (smallTap && pinchPointers.size === 0 && isMapPanTarget(ev.target)) {
      tryDoubleTap(ev.clientX, ev.clientY);
    }
  };

  const bind = (el: HTMLElement) => {
    unbind();
    container = el;
    container.style.touchAction = "none";
    container.addEventListener("wheel", onWheel, { passive: false });
    container.addEventListener("dblclick", onDblClick);
    container.addEventListener("pointerdown", onPointerDown);
    container.addEventListener("pointermove", onPointerMove);
    container.addEventListener("pointerup", endPan);
    container.addEventListener("pointercancel", endPan);
    syncPaused();
  };

  const unbind = () => {
    clearIdleTimer();
    if (container) {
      container.removeEventListener("wheel", onWheel);
      container.removeEventListener("dblclick", onDblClick);
      container.removeEventListener("pointerdown", onPointerDown);
      container.removeEventListener("pointermove", onPointerMove);
      container.removeEventListener("pointerup", endPan);
      container.removeEventListener("pointercancel", endPan);
    }
    container = null;
    panMode = false;
    panPointerId = null;
    pinchPointers.clear();
  };

  return {
    isFollowPaused: () => followPaused,
    getManualView: () => (manual ? { ...manual } : null),
    resumeFollow,
    noteMapInteraction: () => {
      if (followPaused) scheduleIdleResume();
    },
    bind,
    unbind,
    setFollowIdleMs: (ms: number) => {
      followIdleMs = ms;
      if (followPaused) scheduleIdleResume();
    },
  };
}

/** Store auto-follow target on the map container for gesture handlers. */
export function stampAutoMapView(
  container: HTMLElement,
  view: { centerLat: number; centerLon: number; zoom: number },
): void {
  container.dataset.autoCenterLat = String(view.centerLat);
  container.dataset.autoCenterLon = String(view.centerLon);
  container.dataset.autoZoom = String(view.zoom);
}