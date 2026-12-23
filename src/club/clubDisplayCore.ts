import { CHECKIN_STEP_SEC } from "./checkinStep";
import { applyLayoutToEl, type KioskQrLayout } from "./kioskQrLayout";
import {
  createKioskMapPanController,
  stampAutoMapView,
  type KioskMapPanController,
} from "./kioskMapPan";
import {
  createEditLayoutToggleButton,
  createKioskQrLayoutEditor,
  type KioskQrLayoutEditor,
} from "./kioskQrLayoutEditor";
import { createKioskLayoutDrawPanel, type KioskLayoutDrawPanel } from "./kioskLayoutDrawPanel";
import { clampKioskDrawDistanceKm } from "./kioskDrawDistance";
import { startClubPage } from "./i18nPage";
import { bindAppShellMapChrome, bootAppShell } from "../design/appShell";
import { mountCopernicusDemCredit } from "../viz/copernicusCredit";
import {
  computeKioskView,
  latToTileY,
  lonToTileX,
  type KioskViewPadding,
} from "./kioskMapView";
import {
  DEFAULT_TRAIL_MINUTES,
  DEFAULT_TRAIL_RGB,
  FOCUSED_TRAIL_RGB,
  NON_CLUB_TRAIL_RGB,
  matchTrailForAircraft,
  parseTrailMinutes,
  parseTrailsPayload,
  prepareTrailPoints,
  renderTrailsOverlay,
  type FlightTrail,
  type RenderTrailItem,
} from "./liveTrail";
import { subscribeKioskSignals } from "./kioskSync";
import { clubStaffLoginRedirectUrl } from "./safeNext";
import {
  aircraftSourceBadgeLabel,
  formatAircraftListLabel,
  parseTailSource,
  type TailSource,
} from "./tileMapRenderer";
import { t } from "../i18n/index";
import { createDistressKioskUi, type DistressAlertFeed } from "./distressKiosk";
import type { KioskGlobeSceneHandle } from "./kioskGlobeScene";
import { kioskGlobeE2eStubEnabled } from "./kioskGlobeStubGate";
import { probeWebGlAvailable } from "./kioskGlobeProbe";

export type ClubDisplayOpts = {
  statusEl: HTMLParagraphElement;
  qr: HTMLImageElement;
  qrWrap: HTMLDivElement;
  mapLayer: HTMLElement;
  map: HTMLUListElement;
  viewport: HTMLDivElement;
  /** When set, a local hide/show toggle is shown (not persisted). */
  localToggleBtn?: HTMLButtonElement;
  clubNameEl?: HTMLElement;
  viewAllBtn?: HTMLButtonElement;
  emptyEl?: HTMLElement;
  focusDetailEl?: HTMLElement;
  qrEnabled?: () => boolean;
  /** Override login redirect navigation (for unit tests). */
  onRedirectToLogin?: (url: string) => void;
};

type BaseAerodrome = {
  icao: string | null;
  lat: number | null;
  lon: number | null;
  clubName?: string | null;
};

type AircraftPosition = {
  tail: string;
  tailSource?: TailSource;
  flightId?: string;
  pilotName?: string | null;
  trailMinutes?: number;
  nonClub?: boolean;
  otherClub?: boolean;
  fix?: {
    lat: number;
    lon: number;
    alt?: number | null;
    speed?: number | null;
    course?: number | null;
    t?: number;
  } | null;
};

export function mountClubDisplayScreen(opts: ClubDisplayOpts): void {
  const {
    statusEl,
    qr,
    qrWrap,
    mapLayer,
    map,
    viewport,
    localToggleBtn,
    qrEnabled,
  } = opts;
  const toolbarLocal = viewport.querySelector<HTMLDivElement>("#toolbar-local") ?? undefined;
  const onRedirectToLogin =
    opts.onRedirectToLogin ?? ((url: string) => window.location.replace(url));
  const kioskLoginUrl = clubStaffLoginRedirectUrl("/club-screen.html");

  const clubNameEl = resolveClubNameEl(opts.clubNameEl);
  const viewAllBtn = resolveViewAllBtn(opts.viewAllBtn);
  const emptyEl = resolveEmptyEl(opts.emptyEl);
  const focusDetailEl = resolveFocusDetailEl(opts.focusDetailEl);

  let layout: KioskQrLayout = { x: 0.76, y: 0.76, size: 0.22 };
  let clubQrVisible = true;
  let localQrHidden = false;
  let qrStepTimer: number | undefined;
  let layoutPollTimer: number | undefined;
  let mapPollTimer: number | undefined;
  let sseReconnectTimer: number | undefined;
  let refetchDebounceTimer: number | undefined;
  let layoutSource: EventSource | null = null;
  let unsubscribeSignals: (() => void) | null = null;
  let activeLoopStarted = false;
  let sessionEnded = false;
  let canEditKioskLayout = false;
  let layoutEditor: KioskQrLayoutEditor | null = null;
  let drawDistancePanel: KioskLayoutDrawPanel | null = null;
  let mapPanController: KioskMapPanController | null = null;
  let recenterBtn: HTMLButtonElement | null = null;
  let editLayoutBtn: HTMLButtonElement | null = null;
  let backToAdminLink: HTMLAnchorElement | null = null;
  let appliedOpenInLayoutEdit = false;
  const urlParams = new URLSearchParams(window.location.search);
  const unattendedKiosk = urlParams.get("kiosk") === "1";
  const openInLayoutEdit = urlParams.get("layoutEdit") === "1";
  let base: BaseAerodrome | null = null;
  let mapContainer: HTMLElement | null = null;
  let mapRenderRaf: number | undefined;
  let mapBackend: "pending" | "cesium" | "2d" = "pending";
  let globeHandle: KioskGlobeSceneHandle | null = null;
  let globeInitStarted = false;
  let creditsEl: HTMLElement | null = null;
  let pan2dReady = false;
  const tileImageCache = new Map<string, HTMLImageElement>();
  let lastAircraft: AircraftPosition[] = [];
  let lastTrails: FlightTrail[] = [];
  let focusedKey: string | null = null;
  let distressFocusAlertId: string | null = null;
  const distressUi = createDistressKioskUi(() => playDistressBeepFromUi());
  function playDistressBeepFromUi(): void {
    import("./distressKiosk").then((m) => m.playDistressBeep());
  }
  distressUi.mount(mapLayer);

  function aircraftFocusKey(ac: { flightId?: string; tail: string }): string {
    return ac.flightId && ac.flightId.trim().length > 0 ? ac.flightId.trim() : ac.tail;
  }

  function redirectToLoginOnce(): void {
    if (sessionEnded) return;
    sessionEnded = true;
    window.clearInterval(qrStepTimer);
    window.clearInterval(layoutPollTimer);
    window.clearInterval(mapPollTimer);
    window.clearTimeout(sseReconnectTimer);
    window.clearTimeout(refetchDebounceTimer);
    if (layoutSource) {
      layoutSource.close();
      layoutSource = null;
    }
    if (unsubscribeSignals) {
      unsubscribeSignals();
      unsubscribeSignals = null;
    }
    layoutEditor?.destroy();
    layoutEditor = null;
    drawDistancePanel?.destroy();
    drawDistancePanel = null;
    mapPanController?.unbind();
    mapPanController = null;
    onRedirectToLogin(kioskLoginUrl);
    try {
      globeHandle?.destroy();
    } catch {
      /* page is navigating away */
    }
    globeHandle = null;
  }

  function isAuthFailure(status: number): boolean {
    return status === 401 || status === 403;
  }

  function resolveClubNameEl(provided?: HTMLElement): HTMLElement | null {
    if (provided) return provided;
    const existing = viewport.querySelector<HTMLElement>("#club-name");
    if (existing) return existing;
    const headerMain = viewport.querySelector<HTMLElement>(".kiosk-header-main");
    if (!headerMain) return null;
    const el = document.createElement("p");
    el.id = "club-name";
    el.className = "kiosk-club-name";
    el.hidden = true;
    headerMain.prepend(el);
    return el;
  }

  function resolveViewAllBtn(provided?: HTMLButtonElement): HTMLButtonElement | null {
    if (provided) return provided;
    const existing = viewport.querySelector<HTMLButtonElement>("#btn-view-all");
    if (existing) return existing;
    const toolbar = viewport.querySelector<HTMLElement>("#toolbar-local");
    if (!toolbar) return null;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.id = "btn-view-all";
    btn.className = "btn-secondary";
    btn.hidden = true;
    toolbar.prepend(btn);
    return btn;
  }

  function resolveEmptyEl(provided?: HTMLElement): HTMLElement {
    if (provided) return provided;
    const existing = viewport.querySelector<HTMLElement>("#map-empty");
    if (existing) return existing;
    const el = document.createElement("p");
    el.id = "map-empty";
    el.className = "kiosk-empty";
    el.setAttribute("role", "status");
    el.setAttribute("aria-live", "polite");
    el.hidden = true;
    map.parentElement?.insertBefore(el, map);
    return el;
  }

  function resolveFocusDetailEl(provided?: HTMLElement): HTMLElement {
    if (provided) return provided;
    const existing = viewport.querySelector<HTMLElement>("#focus-detail");
    if (existing) return existing;
    const el = document.createElement("div");
    el.id = "focus-detail";
    el.className = "kiosk-focus-detail";
    el.setAttribute("role", "region");
    el.setAttribute("aria-live", "polite");
    el.hidden = true;
    map.insertAdjacentElement("afterend", el);
    return el;
  }

  function syncClubName(): void {
    if (!clubNameEl) return;
    const name = typeof base?.clubName === "string" ? base.clubName.trim() : "";
    if (name) {
      clubNameEl.textContent = name;
      clubNameEl.hidden = false;
    } else {
      clubNameEl.textContent = "";
      clubNameEl.hidden = true;
    }
  }

  function toggleFocusAircraft(key: string): void {
    focusedKey = focusedKey === key ? null : key;
    renderCurrentState();
  }

  function clearFocus(): void {
    const hadFocus = focusedKey !== null;
    focusedKey = null;
    if (globeHandle) {
      globeHandle.resumeFollow();
    } else if (hadFocus || mapPanController?.isFollowPaused()) {
      mapPanController?.resumeFollow();
    }
    renderCurrentState();
  }

  function scheduleMapRender(): void {
    if (sessionEnded) return;
    if (mapRenderRaf !== undefined) return;
    mapRenderRaf = window.requestAnimationFrame(() => {
      mapRenderRaf = undefined;
      renderKioskMap(lastAircraft);
    });
  }

  function startQrRefreshLoop(): void {
    window.clearInterval(qrStepTimer);
    qrStepTimer = window.setInterval(() => {
      if (!sessionEnded && showQr()) refreshQrImage();
    }, CHECKIN_STEP_SEC * 1000);
  }

  function refreshQrImage(): void {
    if (sessionEnded || !showQr()) return;
    qr.src = `/api/club/screen/qr.svg?t=${Date.now()}`;
  }

  function showQr(): boolean {
    const enabled = qrEnabled?.() ?? true;
    return enabled && clubQrVisible && !localQrHidden;
  }

  function applyMapLayout(): void {
    mapLayer.classList.toggle("map-expanded", !showQr());
  }

  function viewportAspect(): number {
    const rect = viewport.getBoundingClientRect();
    const w = rect.width > 0 ? rect.width : viewport.clientWidth || 16;
    const h = rect.height > 0 ? rect.height : viewport.clientHeight || 9;
    return w / h;
  }

  function paintQr(): void {
    const visible = showQr();
    qrWrap.hidden = !visible;
    applyMapLayout();
    if (visible) {
      applyLayoutToEl(qrWrap, layout, viewport);
    } else {
      qr.removeAttribute("src");
    }
    layoutEditor?.syncChrome();
  }

  function clearLayoutEditQueryParam(): void {
    const url = new URL(window.location.href);
    if (!url.searchParams.has("layoutEdit")) return;
    url.searchParams.delete("layoutEdit");
    const qs = url.searchParams.toString();
    window.history.replaceState({}, "", qs ? `${url.pathname}?${qs}` : url.pathname);
  }

  function syncEditLayoutBtnLabel(): void {
    if (!editLayoutBtn) return;
    const on = editLayoutBtn.getAttribute("aria-pressed") === "true";
    editLayoutBtn.textContent = on
      ? t("kiosk.editVisualizationDone")
      : t("kiosk.editVisualization");
    editLayoutBtn.title = t("kiosk.editVisualizationToggleAria");
    editLayoutBtn.setAttribute("aria-label", t("kiosk.editVisualizationToggleAria"));
  }

  function setLayoutEditMode(on: boolean): void {
    if (!canEditKioskLayout || unattendedKiosk) return;
    if (editLayoutBtn) {
      editLayoutBtn.setAttribute("aria-pressed", on ? "true" : "false");
      syncEditLayoutBtnLabel();
    }
    layoutEditor?.setEditMode(on);
    layoutEditor?.syncChrome();
    drawDistancePanel?.syncChrome();
    if (!on) clearLayoutEditQueryParam();
  }

  function ensureLayoutChrome(): void {
    if (!toolbarLocal || unattendedKiosk) return;

    if (canEditKioskLayout && !backToAdminLink) {
      backToAdminLink = document.createElement("a");
      backToAdminLink.id = "kiosk-back-to-admin";
      backToAdminLink.className = "btn-secondary kiosk-back-to-admin";
      backToAdminLink.href = "/club-admin-kiosk.html";
      backToAdminLink.textContent = t("kiosk.backToAdmin");
      toolbarLocal.prepend(backToAdminLink);
    }

    if (!recenterBtn) {
      recenterBtn = document.createElement("button");
      recenterBtn.type = "button";
      recenterBtn.id = "btn-recenter-map";
      recenterBtn.className = "btn-secondary";
      recenterBtn.hidden = true;
      recenterBtn.textContent = t("kiosk.recenter");
      recenterBtn.addEventListener("click", () => {
        focusedKey = null;
        if (globeHandle) {
          globeHandle.resumeFollow();
        } else {
          mapPanController?.resumeFollow();
        }
        scheduleMapRender();
      });
      toolbarLocal.appendChild(recenterBtn);
    }

    if (canEditKioskLayout && !editLayoutBtn) {
      toolbarLocal.classList.add("kiosk-toolbar-can-edit");
      editLayoutBtn = createEditLayoutToggleButton(toolbarLocal, (on) => {
        setLayoutEditMode(on);
      });
    }

    if (!drawDistancePanel) {
      drawDistancePanel = createKioskLayoutDrawPanel({
        anchorToolbar: toolbarLocal,
        getLayout: () => layout,
        setLayout: (next) => {
          layout = next;
        },
        getAspect: viewportAspect,
        onDrawDistanceKmChange: (km) => {
          globeHandle?.setDrawDistanceKm(km);
        },
        canEdit: () =>
          Boolean(layoutEditor?.isEditMode()) && canEditKioskLayout && !unattendedKiosk,
      });
    }

    if (!layoutEditor) {
      layoutEditor = createKioskQrLayoutEditor({
        qrWrap,
        qrImg: qr,
        viewport,
        getLayout: () => layout,
        setLayout: (next) => {
          layout = next;
        },
        paintQr,
        getAspect: viewportAspect,
        canEdit: () => canEditKioskLayout && !unattendedKiosk,
        isUnattendedKiosk: () => unattendedKiosk,
        onSaveError: (message) => {
          statusEl.setAttribute("role", "alert");
          statusEl.textContent = message;
        },
      });
    }

    if (
      openInLayoutEdit &&
      !appliedOpenInLayoutEdit &&
      canEditKioskLayout &&
      editLayoutBtn &&
      layoutEditor
    ) {
      appliedOpenInLayoutEdit = true;
      setLayoutEditMode(true);
    }
  }

  async function probeLayoutAdmin(): Promise<void> {
    if (unattendedKiosk) return;
    const res = await fetch("/api/admin/kiosk-layout", { credentials: "same-origin" });
    if (res.status === 401 || res.status === 403) {
      canEditKioskLayout = false;
      return;
    }
    canEditKioskLayout = res.ok;
    if (canEditKioskLayout) ensureLayoutChrome();
  }

  function syncLocalToggleLabel(): void {
    if (!localToggleBtn) return;
    localToggleBtn.textContent = localQrHidden
      ? t("kiosk.qrShow")
      : t("kiosk.qrHide");
  }

  function syncViewAllButton(): void {
    if (!viewAllBtn) return;
    viewAllBtn.textContent = t("kiosk.viewAll");
    viewAllBtn.hidden = focusedKey === null;
  }

  async function refreshBase(): Promise<boolean> {
    if (sessionEnded) return false;
    const res = await fetch("/api/display/base", { credentials: "same-origin" });
    if (isAuthFailure(res.status)) {
      redirectToLoginOnce();
      return false;
    }
    if (!res.ok) return false;
    base = (await res.json()) as BaseAerodrome;
    syncClubName();
    return true;
  }

  function renderAircraftList(aircraft: AircraftPosition[]): void {
    const activeChipKey =
      document.activeElement instanceof HTMLButtonElement &&
      map.contains(document.activeElement)
        ? document.activeElement.dataset.focusKey ?? document.activeElement.dataset.tail ?? null
        : null;

    if (aircraft.length === 0) {
      map.replaceChildren();
      emptyEl.textContent = t("kiosk.noAircraft");
      emptyEl.hidden = false;
      return;
    }

    emptyEl.hidden = true;
    map.replaceChildren(
      ...aircraft.map((row) => {
        const li = document.createElement("li");
        const btn = document.createElement("button");
        const key = aircraftFocusKey(row);
        const tailSource = parseTailSource(row.tailSource);
        const nonClub = row.nonClub === true;
        const otherClub = row.otherClub === true;
        const badgeLabel = aircraftSourceBadgeLabel({ tailSource, nonClub, otherClub });
        btn.type = "button";
        btn.className = "kiosk-tail-chip";
        btn.dataset.tail = row.tail;
        btn.dataset.focusKey = key;
        if (tailSource) {
          btn.dataset.tailSource = tailSource;
        }
        const isFocused = focusedKey === key;
        btn.setAttribute("aria-pressed", isFocused ? "true" : "false");
        if (isFocused) btn.classList.add("is-focused");
        if (badgeLabel) {
          btn.classList.add("is-non-club");
          if (tailSource === "pilot") btn.classList.add("is-pilot-tail");
          btn.setAttribute("data-non-club", "true");
          if (otherClub) btn.setAttribute("data-other-club", "true");
          btn.textContent = formatAircraftListLabel({
            tail: row.tail,
            pilotName: row.pilotName,
            tailSource,
            nonClub,
            otherClub,
          });
        } else {
          btn.textContent = formatAircraftListLabel(
            { tail: row.tail, pilotName: row.pilotName, tailSource, nonClub, otherClub },
            { fallbackPilotDash: true },
          );
        }
        btn.addEventListener("click", () => {
          toggleFocusAircraft(key);
        });
        li.appendChild(btn);
        return li;
      }),
    );

    if (activeChipKey) {
      const target = Array.from(
        map.querySelectorAll<HTMLButtonElement>("button[data-tail]"),
      ).find((b) => (b.dataset.focusKey ?? b.dataset.tail) === activeChipKey);
      target?.focus({ preventScroll: true });
    }
  }

  function renderFocusDetail(aircraft: AircraftPosition[]): void {
    const focused = focusedKey
      ? aircraft.find((a) => aircraftFocusKey(a) === focusedKey) ?? null
      : null;

    if (!focused) {
      focusDetailEl.hidden = true;
      focusDetailEl.replaceChildren();
      return;
    }

    focusDetailEl.setAttribute("aria-label", t("kiosk.focusedAircraftAria"));
    const parts: HTMLElement[] = [];

    const tailEl = document.createElement("strong");
    tailEl.className = "kiosk-focus-tail";
    tailEl.textContent = focused.tail;
    parts.push(tailEl);

    const focusedSource = parseTailSource(focused.tailSource);
    const focusedBadge = aircraftSourceBadgeLabel({
      tailSource: focusedSource,
      nonClub: focused.nonClub === true,
      otherClub: focused.otherClub === true,
    });
    if (focusedBadge) {
      const badgeEl = document.createElement("span");
      badgeEl.className = "kiosk-focus-item kiosk-non-club-badge";
      badgeEl.setAttribute("data-non-club-label", "true");
      badgeEl.setAttribute("data-tail-source-label", focusedSource ?? "club");
      badgeEl.textContent = focusedBadge;
      parts.push(badgeEl);
    }

    const pilotName =
      typeof focused.pilotName === "string" && focused.pilotName.trim().length > 0
        ? focused.pilotName.trim()
        : null;
    if (pilotName) {
      const pilotEl = document.createElement("span");
      pilotEl.className = "kiosk-focus-item";
      pilotEl.dataset.detail = "pilot";
      pilotEl.textContent = pilotName;
      parts.push(pilotEl);
    }

    const alt = focused.fix?.alt;
    if (typeof alt === "number" && Number.isFinite(alt)) {
      const altEl = document.createElement("span");
      altEl.className = "kiosk-focus-item";
      altEl.dataset.detail = "alt";
      altEl.textContent = `${t("kiosk.detailAltitude")}: ${Math.round(alt)} m`;
      parts.push(altEl);
    }

    const speed = focused.fix?.speed;
    if (typeof speed === "number" && Number.isFinite(speed)) {
      const spdEl = document.createElement("span");
      spdEl.className = "kiosk-focus-item";
      spdEl.dataset.detail = "speed";
      spdEl.textContent = `${t("kiosk.detailSpeed")}: ${Math.round(speed * 3.6)} km/h`;
      parts.push(spdEl);
    }

    focusDetailEl.replaceChildren(...parts);
    focusDetailEl.hidden = false;
  }

  function renderCurrentState(): void {
    renderAircraftList(lastAircraft);
    renderFocusDetail(lastAircraft);
    syncViewAllButton();
    renderKioskMap(lastAircraft);
  }

  async function refreshMap(): Promise<void> {
    if (sessionEnded) return;
    const [res, trailsRes] = await Promise.all([
      fetch("/api/display/map", { credentials: "same-origin" }),
      fetch("/api/display/map/trails", { credentials: "same-origin" }).catch(() => null),
    ]);
    if (isAuthFailure(res.status) || (trailsRes && isAuthFailure(trailsRes.status))) {
      redirectToLoginOnce();
      return;
    }
    if (!res.ok) return;
    const data = (await res.json()) as {
      aircraft: AircraftPosition[];
      distressAlerts?: Array<{
        alertId?: string;
        status?: string;
        aircraftRegistration?: string | null;
        lastTMs?: number;
        lastLat?: number;
        lastLon?: number;
        backupDisclaimer?: string;
      }>;
    };
    const trailsData =
      trailsRes && trailsRes.ok
        ? parseTrailsPayload(await trailsRes.json().catch(() => null))
        : [];
    if (sessionEnded) return;

    lastAircraft = data.aircraft ?? [];
    lastTrails = trailsData;
    const distressFeeds: DistressAlertFeed[] = (data.distressAlerts ?? [])
      .filter((a) => typeof a.alertId === "string")
      .map((a) => ({
        alertId: a.alertId as string,
        status: a.status ?? "active",
        aircraftRegistration: a.aircraftRegistration,
        lastTMs: a.lastTMs ?? Date.now(),
        lastLat: a.lastLat ?? 0,
        lastLon: a.lastLon ?? 0,
        backupDisclaimer: a.backupDisclaimer ?? "",
      }));
    distressUi.update(distressFeeds);
    const newest = distressUi.focusNewest(distressFeeds);
    if (newest) {
      distressFocusAlertId = newest;
      const focusId = distressFocusAlertId;
      const match = lastAircraft.find(
        (ac) =>
          ac.flightId === focusId ||
          distressFeeds.some(
            (d) =>
              d.alertId === focusId &&
              d.aircraftRegistration &&
              d.aircraftRegistration === ac.tail,
          ),
      );
      if (match) focusedKey = aircraftFocusKey(match);
    }
    if (focusedKey !== null && !lastAircraft.some((a) => aircraftFocusKey(a) === focusedKey)) {
      focusedKey = null;
    }

    renderCurrentState();
  }

  function getMapViewportPx(): { w: number; h: number } {
    const rect = (mapContainer ?? mapLayer).getBoundingClientRect();
    const w = rect.width > 0 ? rect.width : mapLayer.clientWidth || viewport.offsetWidth || 1280;
    const h = rect.height > 0 ? rect.height : mapLayer.clientHeight || viewport.offsetHeight || 720;
    return { w, h };
  }

  function getMapPadding(mapPx: { w: number; h: number }): KioskViewPadding {
    const barEl = viewport.querySelector<HTMLElement>("#aircraft-bar") ?? map;
    const barHeight = barEl ? barEl.getBoundingClientRect().height : 0;
    const topSafe = Math.min(Math.round(mapPx.h * 0.45), Math.max(56, Math.ceil(barHeight) + 48));
    const sideSafe = Math.min(Math.round(mapPx.w * 0.2), 56);
    const bottomSafe = Math.min(Math.round(mapPx.h * 0.2), 48);
    return { top: topSafe, right: sideSafe, bottom: bottomSafe, left: sideSafe };
  }

  function kioskFollowIdleMs(): number | undefined {
    const ms = (window as unknown as { __fvKioskFollowIdleMs?: number }).__fvKioskFollowIdleMs;
    return typeof ms === "number" ? ms : undefined;
  }

  function ensureMapContainer(): void {
    if (mapContainer) return;
    mapContainer = document.createElement("div");
    mapContainer.id = "kiosk-map";
    mapContainer.setAttribute("data-testid", "kiosk-map");
    mapContainer.style.cssText = `
      position: absolute;
      inset: 0;
      overflow: hidden;
      z-index: 1;
    `;
    mapLayer.prepend(mapContainer);
    startMapBackend();
  }

  function ensure2dPanController(): void {
    if (pan2dReady || !mapContainer) return;
    pan2dReady = true;
    mapPanController = createKioskMapPanController({
      followIdleMs: kioskFollowIdleMs(),
      onFollowPausedChange: (paused) => {
        if (recenterBtn) recenterBtn.hidden = !paused;
        mapContainer?.setAttribute("data-user-view", paused ? "true" : "false");
        if (!paused && !sessionEnded) scheduleMapRender();
      },
      onManualViewChange: () => {
        if (!sessionEnded) scheduleMapRender();
      },
    });
    mapPanController.bind(mapContainer);
    const attribution = document.createElement("div");
    attribution.style.cssText = `
      position: absolute;
      bottom: 0.5rem;
      right: 0.5rem;
      font-size: 0.75rem;
      opacity: 0.7;
      background: rgba(0, 0, 0, 0.5);
      padding: 0.25rem 0.5rem;
      border-radius: 4px;
      pointer-events: none;
      z-index: 4;
    `;
    attribution.textContent = "Esri";
    mountCopernicusDemCredit(attribution);
    attribution.setAttribute("data-2d-attribution", "true");
    mapContainer.appendChild(attribution);
  }

  function startMapBackend(): void {
    if (globeInitStarted || !mapContainer) return;
    globeInitStarted = true;
    const failTo2d = () => {
      mapBackend = "2d";
      mapContainer?.setAttribute("data-map-renderer", "2d");
      ensure2dPanController();
      if (!sessionEnded) render2dTileMap(lastAircraft);
    };
    const forceKiosk2d =
      typeof window !== "undefined" &&
      (window as unknown as { __fvForceKiosk2d?: boolean }).__fvForceKiosk2d === true;
    if (forceKiosk2d || !probeWebGlAvailable()) {
      failTo2d();
      return;
    }
    void (async () => {
      try {
        creditsEl = document.createElement("div");
        creditsEl.className = "kiosk-cesium-credits";
        creditsEl.style.cssText = `
          position: absolute;
          bottom: 0.35rem;
          left: 0.35rem;
          max-width: 45%;
          font-size: 0.68rem;
          opacity: 0.78;
          pointer-events: none;
          z-index: 2;
        `;
        mapContainer?.appendChild(creditsEl);
        const globeCallbacks = {
          followIdleMs: kioskFollowIdleMs(),
          onAircraftPick: (key: string) => toggleFocusAircraft(key),
          onBasePick: () => {
            focusedKey = null;
            globeHandle?.resumeFollow();
            renderCurrentState();
          },
          onFollowPausedChange: (paused: boolean) => {
            if (recenterBtn) recenterBtn.hidden = !paused;
          },
        };
        if (kioskGlobeE2eStubEnabled()) {
          const mod = await import("./kioskGlobeE2eStub");
          globeHandle = mod.createKioskGlobeE2eStub(mapContainer!, creditsEl, globeCallbacks);
          globeHandle.setDrawDistanceKm(clampKioskDrawDistanceKm(layout.drawDistanceKm));
        } else {
          const mod = await import("./kioskGlobeScene");
          globeHandle = await mod.createKioskGlobeScene(mapContainer!, creditsEl, globeCallbacks);
          globeHandle.setDrawDistanceKm(clampKioskDrawDistanceKm(layout.drawDistanceKm));
        }
        mapBackend = "cesium";
        if (!sessionEnded) renderKioskMap(lastAircraft);
      } catch (err) {
        console.error("[clubDisplayCore] kiosk globe init failed:", err);
        creditsEl?.remove();
        creditsEl = null;
        globeHandle?.destroy();
        globeHandle = null;
        failTo2d();
      }
    })();
  }

  type PositionedAircraft = {
    lat: number;
    lon: number;
    t?: number;
    tail: string;
    tailSource?: TailSource;
    flightId?: string;
    focusKey: string;
    trailMinutes?: number;
    nonClub: boolean;
    otherClub: boolean;
    pilotName: string | null;
    fix?: { alt?: number | null };
  };

  function collectPositionedAircraft(aircraft: AircraftPosition[]): PositionedAircraft[] {
    return (aircraft ?? [])
      .filter(
        (a): a is AircraftPosition & {
          fix: { lat: number; lon: number; alt?: number | null; speed?: number | null; t?: number };
        } => a.fix != null && Number.isFinite(a.fix.lat) && Number.isFinite(a.fix.lon),
      )
      .map((a) => ({
        lat: a.fix.lat,
        lon: a.fix.lon,
        t: a.fix.t,
        tail: a.tail,
        tailSource: parseTailSource(a.tailSource),
        flightId: a.flightId,
        focusKey: aircraftFocusKey(a),
        trailMinutes: a.trailMinutes,
        nonClub: a.nonClub === true,
        otherClub: a.otherClub === true,
        pilotName: a.pilotName ?? null,
        fix: a.fix,
      }));
  }

  function buildKioskTrailItems(
    aircraftPositions: PositionedAircraft[],
  ): RenderTrailItem[] {
    if (lastTrails.length === 0 || aircraftPositions.length === 0) return [];
    const trailItems: RenderTrailItem[] = [];
    for (const ac of aircraftPositions) {
      const matched = matchTrailForAircraft(lastTrails, ac);
      if (!matched) continue;
      const effectiveMinutes = parseTrailMinutes(
        ac.trailMinutes ?? matched.trailMinutes,
        DEFAULT_TRAIL_MINUTES,
      );
      const pts = prepareTrailPoints(matched.points, effectiveMinutes, {
        t: ac.t,
        lat: ac.lat,
        lon: ac.lon,
      });
      if (pts.length < 2) continue;
      const tailSource = ac.tailSource ?? matched.tailSource;
      const isOtherClub = ac.otherClub || matched.otherClub === true;
      const isNonClub = ac.nonClub || matched.nonClub === true || tailSource === "pilot";
      const isSecondary = isNonClub || isOtherClub;
      trailItems.push({
        flightId: matched.flightId || ac.flightId || "",
        tail: ac.tail,
        tailSource,
        trailMinutes: effectiveMinutes,
        nonClub: isNonClub || undefined,
        otherClub: isOtherClub || undefined,
        points: pts,
        rgb:
          focusedKey === ac.focusKey
            ? FOCUSED_TRAIL_RGB
            : isSecondary
              ? NON_CLUB_TRAIL_RGB
              : DEFAULT_TRAIL_RGB,
      });
    }
    return trailItems;
  }

  function renderKioskMap(aircraft: AircraftPosition[]): void {
    if (sessionEnded) return;
    ensureMapContainer();
    if (!mapContainer) return;

    const mapPx = getMapViewportPx();
    const padding = getMapPadding(mapPx);
    const aircraftPositions = collectPositionedAircraft(aircraft);
    const baseCoords =
      base && base.lat !== null && base.lon !== null
        ? { lat: base.lat, lon: base.lon }
        : null;
    const focusedPos = focusedKey
      ? aircraftPositions.find((a) => a.focusKey === focusedKey) ?? null
      : null;

    const autoView = computeKioskView(baseCoords, aircraftPositions, mapPx, {
      focus: focusedPos ? { lat: focusedPos.lat, lon: focusedPos.lon } : null,
      padding,
    });
    stampAutoMapView(mapContainer, autoView);
    mapContainer.setAttribute("data-view", autoView.viewType);
    if (focusedPos) {
      mapContainer.setAttribute("data-focused-tail", focusedPos.tail);
    } else {
      mapContainer.removeAttribute("data-focused-tail");
    }

    if (mapBackend === "cesium" && globeHandle) {
      globeHandle.sync({
        aircraft: aircraftPositions.map((ac) => ({
          focusKey: ac.focusKey,
          tail: ac.tail,
          lat: ac.lat,
          lon: ac.lon,
          alt: ac.fix?.alt,
          tailSource: ac.tailSource,
          nonClub: ac.nonClub,
          otherClub: ac.otherClub,
        })),
        trails: buildKioskTrailItems(aircraftPositions),
        base:
          base && base.icao && base.lat !== null && base.lon !== null
            ? { icao: base.icao, lat: base.lat, lon: base.lon }
            : null,
        focusedKey,
        view: autoView,
      });
      return;
    }
    if (mapBackend === "2d") {
      render2dTileMap(aircraft);
    }
  }

  function render2dTileMap(aircraft: AircraftPosition[]): void {
    if (!mapContainer) return;
    ensure2dPanController();
    const existingMarkers = mapContainer.querySelectorAll("[data-marker]");
    existingMarkers.forEach((m) => m.remove());
    const existingTrails = mapContainer.querySelectorAll("[data-trails-canvas], [data-trails-layer]");
    existingTrails.forEach((el) => el.remove());

    const mapPx = getMapViewportPx();
    const padding = getMapPadding(mapPx);

    const aircraftPositions = (aircraft ?? [])
      .filter(
        (a): a is AircraftPosition & {
          fix: { lat: number; lon: number; alt?: number | null; speed?: number | null; t?: number };
        } => a.fix != null && Number.isFinite(a.fix.lat) && Number.isFinite(a.fix.lon),
      )
      .map((a) => ({
        lat: a.fix.lat,
        lon: a.fix.lon,
        t: a.fix.t,
        tail: a.tail,
        tailSource: parseTailSource(a.tailSource),
        flightId: a.flightId,
        focusKey: aircraftFocusKey(a),
        trailMinutes: a.trailMinutes,
        nonClub: a.nonClub === true,
        otherClub: a.otherClub === true,
        pilotName: a.pilotName ?? null,
      }));

    const baseCoords =
      base && base.lat !== null && base.lon !== null
        ? { lat: base.lat, lon: base.lon }
        : null;

    const focusedPos = focusedKey
      ? aircraftPositions.find((a) => a.focusKey === focusedKey) ?? null
      : null;

    const autoView = computeKioskView(baseCoords, aircraftPositions, mapPx, {
      focus: focusedPos ? { lat: focusedPos.lat, lon: focusedPos.lon } : null,
      padding,
    });
    stampAutoMapView(mapContainer, autoView);

    const manual = mapPanController?.getManualView();
    const view =
      mapPanController?.isFollowPaused() && manual
        ? {
            ...autoView,
            centerLat: manual.centerLat,
            centerLon: manual.centerLon,
            zoom: manual.zoom,
          }
        : autoView;

    if (mapPanController?.isFollowPaused() && manual) {
      mapContainer.dataset.userCenterLat = String(manual.centerLat);
      mapContainer.dataset.userCenterLon = String(manual.centerLon);
      mapContainer.dataset.userZoom = String(manual.zoom);
    } else {
      mapContainer.removeAttribute("data-user-center-lat");
      mapContainer.removeAttribute("data-user-center-lon");
      mapContainer.removeAttribute("data-user-zoom");
    }

    mapContainer.setAttribute("data-view", view.viewType);
    if (focusedPos) {
      mapContainer.setAttribute("data-focused-tail", focusedPos.tail);
    } else {
      mapContainer.removeAttribute("data-focused-tail");
    }

    renderTiles(view, mapPx);

    if (lastTrails.length > 0 && aircraftPositions.length > 0) {
      const tileSize = 256;
      const centerX = lonToTileX(view.centerLon, view.zoom);
      const centerY = latToTileY(view.centerLat, view.zoom);
      const project = (lat: number, lon: number) => ({
        left: (lonToTileX(lon, view.zoom) - centerX) * tileSize + mapPx.w / 2,
        top: (latToTileY(lat, view.zoom) - centerY) * tileSize + mapPx.h / 2,
      });

      const trailItems: RenderTrailItem[] = [];
      for (const ac of aircraftPositions) {
        const matched = matchTrailForAircraft(lastTrails, ac);
        if (!matched) continue;
        const effectiveMinutes = parseTrailMinutes(
          ac.trailMinutes ?? matched.trailMinutes,
          DEFAULT_TRAIL_MINUTES,
        );
        const pts = prepareTrailPoints(matched.points, effectiveMinutes, {
          t: ac.t,
          lat: ac.lat,
          lon: ac.lon,
        });
        if (pts.length >= 2) {
          const tailSource = ac.tailSource ?? matched.tailSource;
          const isOtherClub = ac.otherClub || matched.otherClub === true;
          const isNonClub = ac.nonClub || matched.nonClub === true || tailSource === "pilot";
          const isSecondary = isNonClub || isOtherClub;
          trailItems.push({
            flightId: matched.flightId || ac.flightId || "",
            tail: ac.tail,
            tailSource,
            trailMinutes: effectiveMinutes,
            nonClub: isNonClub || undefined,
            otherClub: isOtherClub || undefined,
            points: pts,
            rgb:
              focusedKey === ac.focusKey
                ? FOCUSED_TRAIL_RGB
                : isSecondary
                  ? NON_CLUB_TRAIL_RGB
                  : DEFAULT_TRAIL_RGB,
          });
        }
      }

      renderTrailsOverlay(mapContainer, {
        viewportPx: mapPx,
        lineWidthPx: 4,
        items: trailItems,
        project,
      });
    }

    const isSecondary = (ac: { nonClub: boolean; otherClub: boolean; tailSource?: TailSource }) =>
      ac.nonClub || ac.otherClub || ac.tailSource === "pilot";
    const orderedAircraft = [
      ...aircraftPositions.filter(isSecondary),
      ...aircraftPositions.filter((ac) => !isSecondary(ac)),
    ];
    for (const ac of orderedAircraft) {
      renderAircraftMarker(ac, view, mapPx);
    }

    if (base && base.icao && base.lat !== null && base.lon !== null) {
      renderBaseMarker({ lat: base.lat, lon: base.lon, icao: base.icao }, view, mapPx);
    }
  }

  function renderTiles(
    view: ReturnType<typeof computeKioskView>,
    viewportPx: { w: number; h: number },
  ): void {
    const zoom = Math.round(view.zoom);
    const tileSize = 256;

    const existingContainers = mapContainer?.querySelectorAll("[data-tiles]");
    existingContainers?.forEach((c) => c.remove());

    const centerX = lonToTileX(view.centerLon, zoom);
    const centerY = latToTileY(view.centerLat, zoom);

    const scale = Math.pow(2, view.zoom - zoom);
    const halfWidthTiles = viewportPx.w / tileSize / scale / 2;
    const halfHeightTiles = viewportPx.h / tileSize / scale / 2;

    const minX = Math.floor(centerX - halfWidthTiles);
    const maxX = Math.ceil(centerX + halfWidthTiles);
    const minY = Math.floor(centerY - halfHeightTiles);
    const maxY = Math.ceil(centerY + halfHeightTiles);

    const tilesContainer = document.createElement("div");
    tilesContainer.setAttribute("data-tiles", "");
    tilesContainer.style.cssText = `
      position: absolute;
      inset: 0;
      transform-origin: 0 0;
      transform: translate(${viewportPx.w / 2 - scale * centerX * tileSize}px, ${viewportPx.h / 2 - scale * centerY * tileSize}px) scale(${scale});
    `;

    const worldSize = Math.pow(2, zoom);

    for (let x = minX; x <= maxX; x++) {
      for (let y = minY; y <= maxY; y++) {
        const wrappedX = ((x % worldSize) + worldSize) % worldSize;
        const clampedY = Math.max(0, Math.min(y, worldSize - 1));

        const cacheKey = `${zoom}/${clampedY}/${wrappedX}`;
        let tile = tileImageCache.get(cacheKey);
        if (!tile) {
          tile = document.createElement("img");
          tile.setAttribute("data-tile", "");
          tile.src = `https://services.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/${zoom}/${clampedY}/${wrappedX}`;
          tile.alt = "";
          tileImageCache.set(cacheKey, tile);
        }
        tile.style.cssText = `
          position: absolute;
          left: ${x * tileSize}px;
          top: ${y * tileSize}px;
          width: ${tileSize}px;
          height: ${tileSize}px;
          pointer-events: none;
        `;
        tilesContainer.appendChild(tile);
      }
    }

    mapContainer?.appendChild(tilesContainer);
  }

  function renderAircraftMarker(
    ac: {
      lat: number;
      lon: number;
      tail: string;
      tailSource?: TailSource;
      focusKey: string;
      pilotName: string | null;
      nonClub: boolean;
      otherClub: boolean;
    },
    view: ReturnType<typeof computeKioskView>,
    mapPx: { w: number; h: number },
  ): void {
    const zoom = view.zoom;
    const tileSize = 256;

    const x = lonToTileX(ac.lon, zoom);
    const y = latToTileY(ac.lat, zoom);

    const centerX = lonToTileX(view.centerLon, zoom);
    const centerY = latToTileY(view.centerLat, zoom);

    const isFocused = focusedKey === ac.focusKey;
    const badgeLabel = aircraftSourceBadgeLabel(ac);
    const marker = document.createElement("button");
    marker.type = "button";
    const classes = ["kiosk-map-aircraft"];
    if (badgeLabel) classes.push("is-non-club");
    if (ac.tailSource === "pilot") classes.push("is-pilot-tail");
    if (isFocused) classes.push("is-focused");
    marker.className = classes.join(" ");
    marker.setAttribute("data-marker", "aircraft");
    marker.setAttribute("data-tail", ac.tail);
    if (ac.tailSource) {
      marker.setAttribute("data-tail-source", ac.tailSource);
    }
    marker.setAttribute("aria-pressed", isFocused ? "true" : "false");
    marker.style.left = `${(x - centerX) * tileSize + mapPx.w / 2}px`;
    marker.style.top = `${(y - centerY) * tileSize + mapPx.h / 2}px`;
    marker.style.pointerEvents = "auto";
    marker.style.cursor = "pointer";
    if (badgeLabel) {
      marker.setAttribute("data-non-club", "true");
      if (ac.otherClub) {
        marker.setAttribute("data-other-club", "true");
      }
      const tailSpan = document.createElement("span");
      tailSpan.className = "marker-tail";
      tailSpan.textContent = ac.tail;
      const badge = document.createElement("span");
      badge.className = "non-club-tag";
      badge.setAttribute("data-non-club-label", "true");
      badge.setAttribute("data-tail-source-label", ac.tailSource ?? "club");
      badge.textContent = badgeLabel;
      marker.append(tailSpan, badge);
      marker.title = ac.pilotName
        ? `${ac.tail} · ${badgeLabel} · ${ac.pilotName}`
        : `${ac.tail} · ${badgeLabel}`;
    } else {
      marker.textContent = ac.tail;
      if (ac.pilotName) {
        marker.title = `${ac.tail} · ${ac.pilotName}`;
      }
    }
    marker.addEventListener("click", () => {
      toggleFocusAircraft(ac.focusKey);
    });
    mapContainer?.appendChild(marker);
  }

  function renderBaseMarker(
    basePos: { lat: number; lon: number; icao: string },
    view: ReturnType<typeof computeKioskView>,
    mapPx: { w: number; h: number },
  ): void {
    const zoom = view.zoom;
    const tileSize = 256;

    const x = lonToTileX(basePos.lon, zoom);
    const y = latToTileY(basePos.lat, zoom);

    const centerX = lonToTileX(view.centerLon, zoom);
    const centerY = latToTileY(view.centerLat, zoom);

    const marker = document.createElement("div");
    marker.setAttribute("data-marker", "base");
    marker.style.cssText = `
      position: absolute;
      left: ${(x - centerX) * tileSize + mapPx.w / 2}px;
      top: ${(y - centerY) * tileSize + mapPx.h / 2}px;
      transform: translate(-50%, -50%);
      min-width: 28px;
      height: 28px;
      padding: 0 0.35rem;
      background: #22c55e;
      border: 2px solid #fff;
      border-radius: 999px;
      pointer-events: none;
      box-shadow: 0 2px 4px rgba(0,0,0,0.5);
      display: flex;
      align-items: center;
      justify-content: center;
      font-size: 0.65rem;
      font-weight: 700;
      color: #052e16;
      z-index: 2;
    `;
    marker.textContent = basePos.icao;
    mapContainer?.appendChild(marker);
  }

  function applyLayoutDrawDistanceFromServer(): void {
    const km = clampKioskDrawDistanceKm(layout.drawDistanceKm);
    layout.drawDistanceKm = km;
    globeHandle?.setDrawDistanceKm(km);
    drawDistancePanel?.syncChrome();
  }

  async function fetchLayout(): Promise<void> {
    if (sessionEnded) return;
    const res = await fetch("/api/display/kiosk-layout", { credentials: "same-origin" });
    if (isAuthFailure(res.status)) {
      redirectToLoginOnce();
      return;
    }
    if (!res.ok) return;
    layout = (await res.json()) as KioskQrLayout;
    if (sessionEnded) return;
    if (typeof layout.checkinQrVisible === "boolean") {
      clubQrVisible = layout.checkinQrVisible;
    }
    applyLayoutDrawDistanceFromServer();
    paintQr();
    if (showQr() && !qr.src) refreshQrImage();
  }

  function watchLayoutStream(): void {
    if (sessionEnded) return;
    if (layoutSource) {
      layoutSource.close();
      layoutSource = null;
    }
    const source = new EventSource("/api/display/kiosk-layout/stream", {
      withCredentials: true,
    });
    layoutSource = source;
    source.addEventListener("layout", (ev) => {
      if (sessionEnded) return;
      try {
        layout = JSON.parse((ev as MessageEvent).data) as KioskQrLayout;
        applyLayoutDrawDistanceFromServer();
        if (typeof layout.checkinQrVisible === "boolean") {
          clubQrVisible = layout.checkinQrVisible;
        }
        paintQr();
        if (showQr()) refreshQrImage();
      } catch {
        /* ignore */
      }
    });
    source.onerror = () => {
      source.close();
      if (layoutSource === source) layoutSource = null;
      if (sessionEnded) return;
      void fetchLayout().then(() => {
        if (!sessionEnded) {
          window.clearTimeout(sseReconnectTimer);
          sseReconnectTimer = window.setTimeout(watchLayoutStream, 3000);
        }
      });
    };
  }

  async function refetchAll(): Promise<void> {
    if (sessionEnded) return;
    await Promise.all([
      refreshBase().then(() => {
        if (!sessionEnded) return refreshMap();
      }),
      fetchLayout(),
    ]);
    if (!sessionEnded && showQr()) {
      refreshQrImage();
    }
  }

  function scheduleImmediateRefetch(): void {
    if (sessionEnded) return;
    window.clearTimeout(refetchDebounceTimer);
    refetchDebounceTimer = window.setTimeout(() => {
      void refetchAll();
    }, 40);
  }

  async function startActiveLoop(): Promise<void> {
    if (activeLoopStarted || sessionEnded) return;
    activeLoopStarted = true;
    await refreshBase();
    if (sessionEnded) return;
    await Promise.all([fetchLayout(), probeLayoutAdmin()]);
    if (sessionEnded) return;
    ensureLayoutChrome();
    if (localToggleBtn) {
      localToggleBtn.hidden = false;
      syncLocalToggleLabel();
    }
    syncViewAllButton();
    statusEl.textContent = t("kiosk.qrRotateHint", { seconds: String(CHECKIN_STEP_SEC) });
    await refreshMap();
    if (sessionEnded) return;
    watchLayoutStream();
    window.clearInterval(layoutPollTimer);
    layoutPollTimer = window.setInterval(() => void fetchLayout(), 8000);
    startQrRefreshLoop();
    window.clearInterval(mapPollTimer);
    mapPollTimer = window.setInterval(() => void refreshMap(), 5000);
  }

  window.addEventListener("resize", () => {
    if (sessionEnded) return;
    paintQr();
    if (mapContainer) {
      renderKioskMap(lastAircraft);
      globeHandle?.resize();
    }
  });

  window.addEventListener("keydown", (ev) => {
    if (ev.key !== "Escape") return;
    if (sessionEnded || unattendedKiosk || !canEditKioskLayout) return;
    if (!layoutEditor?.isEditMode()) return;
    ev.preventDefault();
    setLayoutEditMode(false);
  });

  window.addEventListener("fv-locale-change", () => {
    if (recenterBtn) recenterBtn.textContent = t("kiosk.recenter");
    if (backToAdminLink) backToAdminLink.textContent = t("kiosk.backToAdmin");
    syncEditLayoutBtnLabel();
    drawDistancePanel?.syncLocale();
  });

  localToggleBtn?.addEventListener("click", () => {
    if (sessionEnded) return;
    localQrHidden = !localQrHidden;
    syncLocalToggleLabel();
    paintQr();
    if (showQr()) refreshQrImage();
  });

  viewAllBtn?.addEventListener("click", () => {
    if (sessionEnded) return;
    clearFocus();
  });

  unsubscribeSignals = subscribeKioskSignals((signal) => {
    if (signal === "logout") {
      redirectToLoginOnce();
      return;
    }
    if (signal === "refetch") {
      scheduleImmediateRefetch();
    }
  });

  void (async () => {
    await startClubPage();
    if (sessionEnded) return;
    if (!unattendedKiosk) {
      await bootAppShell({ hideUpload: true });
      bindAppShellMapChrome(mapLayer);
    }
    await startActiveLoop();
  })();
}
