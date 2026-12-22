import "cesium/Build/Cesium/Widgets/widgets.css";
import "./style.css";
import "./mobileTopbar.css";
import { getAuth, getFlight, entrarUrl, loginUrl, logout, saveFlight, shareUrl, type AuthStatus } from "./api";
import { isTrackFile, mountLibrary, type LibraryHandle } from "./library";
import { formatClock, formatDuration } from "./track/geo";
import { isGeoidReady } from "./geo/geoid";
import {
  installGlobeBootFailureListeners,
  isGlobeSignedIn,
  loadGlobeAuthSession,
  showGlobeBootFailure,
  startGlobeLoadingWatchdog,
  type GlobeBootFailureKind,
  type GlobeSession,
} from "./globe/bootResilience";
import { parseFlight, sampleAt } from "./track/parse";
import { isValidSlug, normalizeSlug, slugFromFileName, slugFromPath } from "./track/slug";
import type { ColorMode, Flight, FlightTag, TrimRange } from "./track/types";
import { clampTrim, fullRange, newTagId, rangeStats, suggestTrim } from "./track/trim";
import { cssForUnit } from "./viz/colors";
import { nextChromeTap, shouldToggleChrome, type ChromeTap } from "./viz/globeChrome";
import {
  bindGlobeDisclosureMenus,
  closeOtherDisclosureMenus,
  focusFirstMenuItem,
  type GlobeDisclosureMenu,
} from "./viz/globeDisclosureMenu";
import {
  applyTelemetryVisibility,
  loadTelemetryVisible,
  saveTelemetryVisible,
  shouldHandlePlaybackShortcut,
  shouldHandleShortcut,
} from "./viz/telemetryVisibility";
import { getLocalFlight, isLocalSlug } from "./live/localFlights";
import { ACC_DIM_M, createLiveRuntime, parseLivePath } from "./live/runtime";
import {
  lowAltToggleVisible,
  readBrowserCenter,
  readLowAltPref,
  startHomePublicFeed,
  writeLowAltPref,
  type HomePublicFeed,
  type PublicTrailFlight,
} from "./live/publicTrails";
import { createE2eFlightViewer } from "./viz/e2eViewerStub";
import type { FlightViewer, PathMode } from "./viz/viewer";
import { e2eGlobeHooksEnabled, type FvE2eSurface } from "./e2eGlobeHooks";
import { initGlobeAdminQr, hideAdminQrOverlay } from "./club/globeAdminQr";
import {
  applyI18nDocument,
  bootI18n,
  getLocale,
  setLocale,
  t,
} from "./i18n/index";
import { friendlyErrorMessage } from "./i18n/errorMessages";

const SAMPLE_URL = `${import.meta.env.BASE_URL}samples/vuelo5.gpx`;
const HANDLE = 10;

const fileInput = document.querySelector<HTMLInputElement>("#file-input")!;
const playButton = document.querySelector<HTMLButtonElement>("#btn-play")!;
const followButton = document.querySelector<HTMLButtonElement>("#btn-follow")!;
const overviewButton = document.querySelector<HTMLButtonElement>("#btn-overview")!;
const shareButton = document.querySelector<HTMLButtonElement>("#btn-share")!;
const slugInput = document.querySelector<HTMLInputElement>("#slug-input")!;
const skipButton = document.querySelector<HTMLButtonElement>("#btn-skip-ground")!;
const startHereButton = document.querySelector<HTMLButtonElement>("#btn-start-here")!;
const endHereButton = document.querySelector<HTMLButtonElement>("#btn-end-here")!;
const tagButton = document.querySelector<HTMLButtonElement>("#btn-tag")!;
const speedSelect = document.querySelector<HTMLSelectElement>("#play-speed")!;
const profile = document.querySelector<HTMLCanvasElement>("#profile")!;
const statusEl = document.querySelector<HTMLParagraphElement>("#status")!;
const globeLoadingEl = document.querySelector<HTMLParagraphElement>("#globe-loading")!;
const globeBootError = document.querySelector<HTMLDivElement>("#globe-boot-error")!;
const globeBootErrorMsg = document.querySelector<HTMLParagraphElement>("#globe-boot-error-msg")!;
const globeReloadBtn = document.querySelector<HTMLButtonElement>("#btn-globe-reload")!;
const demoBanner = document.querySelector<HTMLParagraphElement>("#demo-banner")!;
const globeEmpty = document.querySelector<HTMLDivElement>("#globe-empty")!;
const emptyLibraryBtn = document.querySelector<HTMLButtonElement>("#btn-empty-library")!;
const emptyFileBtn = document.querySelector<HTMLButtonElement>("#btn-empty-file")!;
const hud = document.querySelector<HTMLElement>("#hud")!;
const hudToggle = document.querySelector<HTMLButtonElement>("#btn-hud")!;
const transport = document.querySelector<HTMLElement>(".transport")!;
const nameEl = document.querySelector<HTMLParagraphElement>("#flight-name")!;
const summaryEl = document.querySelector<HTMLParagraphElement>("#summary")!;
const tagList = document.querySelector<HTMLDivElement>("#tag-list")!;
const tagDialog = document.querySelector<HTMLDialogElement>("#tag-dialog")!;
const tagForm = document.querySelector<HTMLFormElement>("#tag-form")!;
const tagLabel = document.querySelector<HTMLInputElement>("#tag-label")!;
const fileButton = document.querySelector<HTMLButtonElement>("#btn-file")!;
const fileMenu = document.querySelector<HTMLDivElement>("#file-menu")!;
const filePanel = document.querySelector<HTMLDivElement>("#file-panel")!;
const tagsButton = document.querySelector<HTMLButtonElement>("#btn-tags")!;
const tagsPanel = document.querySelector<HTMLDivElement>("#tags-panel")!;
const moreButton = document.querySelector<HTMLButtonElement>("#btn-more")!;
const morePanel = document.querySelector<HTMLDivElement>("#more-panel")!;
const telemetryToggle = document.querySelector<HTMLButtonElement>("#btn-telemetry")!;
const hudGrid = document.querySelector<HTMLElement>("#hud-grid")!;
const chromeRestore = document.querySelector<HTMLButtonElement>("#btn-chrome-restore")!;
const cesiumContainer = document.getElementById("cesiumContainer")!;
let shareButtonLabel = "";
const authHint = document.querySelector<HTMLParagraphElement>("#auth-hint")!;
const loginLink = document.querySelector<HTMLAnchorElement>("#btn-login")!;
const logoutButton = document.querySelector<HTMLButtonElement>("#btn-logout")!;
const accountLink = document.querySelector<HTMLAnchorElement>("#btn-account")!;
const adminQrButton = document.querySelector<HTMLButtonElement>("#btn-admin-qr");
const lowAltToggle = document.querySelector<HTMLLabelElement>("#low-alt-toggle");
const lowAltInput = document.querySelector<HTMLInputElement>("#low-alt-input");
let homeFeed: HomePublicFeed | null = null;
let homeFeedActive = false;

let auth: AuthStatus = { authenticated: false, configured: true, canManageLibrary: false };
let library: LibraryHandle | null = null;

let session: GlobeSession = { loggedIn: false, clubAdmin: false };
let bootFailureShown = false;
let bootFinished = false;

function syncPlayLabel(): void {
  playButton.textContent = playing ? t("globe.pause") : t("globe.play");
}

function refreshGlobeChrome(): void {
  applyI18nDocument();
  shareButtonLabel = t("globe.saveCopyLink");
  syncAuthUi();
  syncPlayLabel();
  refreshTrimStats();
  renderHud();
  document.querySelector<HTMLButtonElement>("#btn-lang")!.textContent =
    getLocale().toUpperCase();
}

function syncAuthUi(): void {
  loginLink.href = entrarUrl();
  const showAccount = isGlobeSignedIn(session, auth);
  loginLink.hidden = showAccount;
  logoutButton.hidden = !auth.legacyAuthenticated;

  if (session.clubAdmin) {
    accountLink.href = "/club-admin-map.html";
    accountLink.dataset.i18n = "nav.clubAdmin";
  } else {
    accountLink.href = "/account-clubs.html";
    accountLink.dataset.i18n = "nav.myAccount";
  }
  accountLink.hidden = !showAccount;

  if (adminQrButton) {
    adminQrButton.hidden = !session.clubAdmin;
    if (!session.clubAdmin) {
      hideAdminQrOverlay();
    }
  }

  if (showAccount) {
    accountLink.textContent = t(accountLink.dataset.i18n as string);
  }

  library?.setAuth(auth);
  syncLowAltControl();
  if (!auth.configured) {
    authHint.hidden = false;
    authHint.textContent = t("globe.uploadLocked");
    shareButton.textContent = t("globe.saveLocked");
    return;
  }
  if (showAccount) {
    authHint.hidden = true;
  } else {
    authHint.hidden = false;
    authHint.textContent = t("globe.logInToUpload");
  }
  if (auth.authenticated) {
    shareButton.textContent = shareButtonLabel || t("globe.saveCopyLink");
  } else {
    shareButton.textContent = t("globe.logInToSave");
  }
}

const ctx = profile.getContext("2d")!;

let flight: Flight | null = null;
let trackText = "";
let trim: TrimRange | null = null;
let tags: FlightTag[] = [];
let playing = false;
let follow = true;
let colorMode: ColorMode = "altitude";
let pathMode: PathMode = "trace";
let cursorMs = 0;
let lastFrame = 0;
let playSpeed = Number(speedSelect.value);
let drag: "start" | "end" | "seek" | null = null;
let applyTrim: ((fly?: boolean) => Promise<void>) | null = null;
let seekPlayhead: ((timeMs: number) => void) | null = null;
let liveFollowing = true;
let liveRuntime: ReturnType<typeof createLiveRuntime> | null = null;
let telemetryVisible = loadTelemetryVisible();

function syncTelemetryUi(): void {
  const wasHidden = hud.hidden;
  applyTelemetryVisibility({
    hud,
    toggleButton: telemetryToggle,
    body: document.body,
    visible: telemetryVisible,
    hasFlight: Boolean(flight && trim),
  });
  if (hud.hidden !== wasHidden) {
    layoutHud();
  }
}

function toggleTelemetry(): void {
  telemetryVisible = !telemetryVisible;
  saveTelemetryVisible(telemetryVisible);
  syncTelemetryUi();
}

function pathSlug(): string | null {
  return slugFromPath(window.location.pathname);
}

function syncLowAltControl(): void {
  if (!lowAltToggle || !lowAltInput) return;
  const signedIn = isGlobeSignedIn(session, auth);
  const show = lowAltToggleVisible(signedIn, homeFeedActive);
  lowAltToggle.hidden = !show;
  if (show) lowAltInput.checked = readLowAltPref(sessionStorage);
}

function isGlobeLoadingVisible(): boolean {
  return document.body.classList.contains("globe-loading") && !globeLoadingEl.hidden;
}

function reportGlobeBootFailure(kind: GlobeBootFailureKind, reason?: unknown): void {
  if (bootFailureShown) return;
  if (bootFinished && !isGlobeLoadingVisible()) return;
  bootFailureShown = true;
  if (reason != null) {
    console.error("[globe] boot failed:", reason);
  }
  showGlobeBootFailure({
    kind,
    message: t(kind === "stall" ? "globe.bootStalled" : "globe.bootFailed"),
    reloadLabel: t("globe.reload"),
    setGlobeLoading,
    errorRoot: globeBootError,
    messageEl: globeBootErrorMsg,
    reloadBtn: globeReloadBtn,
  });
}

function setStatus(text: string | null, opts?: { error?: boolean }): void {
  if (!text) {
    statusEl.hidden = true;
    statusEl.textContent = "";
    statusEl.classList.remove("status-error");
    return;
  }
  statusEl.hidden = false;
  statusEl.textContent = text;
  statusEl.classList.toggle("status-error", Boolean(opts?.error));
}

function setGlobeLoading(loading: boolean): void {
  document.body.classList.toggle("globe-loading", loading);
  globeLoadingEl.hidden = !loading;
}

function setDemoSample(show: boolean): void {
  demoBanner.hidden = !show;
}

function showMissingFlight(): void {
  document.body.classList.add("globe-missing-flight");
  globeEmpty.hidden = false;
  setGlobeLoading(false);
  setDemoSample(false);
  setStatus(null);
  nameEl.removeAttribute("data-i18n");
  nameEl.textContent = t("globe.flightNotFoundTitle");
}

function xForTime(timeMs: number, width: number, pad: number): number {
  if (!flight) return pad;
  return pad + ((timeMs - flight.points[0].time) / flight.durationMs) * (width - pad * 2);
}

function timeForX(x: number, width: number, pad: number): number {
  if (!flight) return 0;
  const u = Math.min(1, Math.max(0, (x - pad) / (width - pad * 2)));
  return flight.points[0].time + u * flight.durationMs;
}

function resizeProfile(): void {
  const ratio = window.devicePixelRatio || 1;
  const width = profile.clientWidth;
  const height = Math.max(48, profile.clientHeight || 100);
  profile.width = Math.max(1, Math.floor(width * ratio));
  profile.height = Math.floor(height * ratio);
  ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
  maybeDrawProfile(true);
}

function drawProfile(): void {
  const width = profile.clientWidth;
  const height = Math.max(48, profile.clientHeight || 100);
  ctx.clearRect(0, 0, width, height);
  if (!flight || !trim) return;

  const pts = flight.points;
  const pad = 10;
  const span = Math.max(1, flight.maxAlt - flight.minAlt);
  const xOf = (t: number) => xForTime(t, width, pad);
  const yOf = (alt: number) => height - pad - ((alt - flight!.minAlt) / span) * (height - pad * 2);

  ctx.beginPath();
  pts.forEach((p, i) => {
    if (i === 0) ctx.moveTo(xOf(p.time), yOf(p.alt));
    else ctx.lineTo(xOf(p.time), yOf(p.alt));
  });
  ctx.lineTo(width - pad, height - pad);
  ctx.lineTo(pad, height - pad);
  ctx.closePath();
  ctx.fillStyle = "rgba(103, 232, 249, 0.08)";
  ctx.fill();

  ctx.beginPath();
  pts.forEach((p, i) => {
    if (i === 0) ctx.moveTo(xOf(p.time), yOf(p.alt));
    else ctx.lineTo(xOf(p.time), yOf(p.alt));
  });
  ctx.strokeStyle = "rgba(167, 243, 208, 0.35)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  const startX = xOf(trim.startMs);
  const endX = xOf(trim.endMs);
  ctx.fillStyle = "rgba(7, 9, 13, 0.55)";
  ctx.fillRect(pad, pad / 2, Math.max(0, startX - pad), height - pad);
  ctx.fillRect(endX, pad / 2, Math.max(0, width - pad - endX), height - pad);

  const window = trim;
  ctx.beginPath();
  const inner = pts.filter((p) => p.time >= window.startMs && p.time <= window.endMs);
  inner.forEach((p, i) => {
    if (i === 0) ctx.moveTo(xOf(p.time), yOf(p.alt));
    else ctx.lineTo(xOf(p.time), yOf(p.alt));
  });
  ctx.strokeStyle = cssForUnit(0.55);
  ctx.lineWidth = 2.4;
  ctx.stroke();

  for (const tag of tags) {
    const x = xOf(tag.timeMs);
    ctx.fillStyle = "#fbbf24";
    ctx.beginPath();
    ctx.moveTo(x, 6);
    ctx.lineTo(x + 5, 16);
    ctx.lineTo(x - 5, 16);
    ctx.closePath();
    ctx.fill();
  }

  ctx.fillStyle = "#ecebff";
  ctx.fillRect(startX - 3, 8, 6, height - 16);
  ctx.fillRect(endX - 3, 8, 6, height - 16);

  const playX = xOf(cursorMs);
  ctx.fillStyle = "#fff";
  ctx.fillRect(playX - 1, pad / 2, 2, height - pad);
}

function renderTags(): void {
  tagList.innerHTML = "";
  if (tags.length === 0) {
    tagList.hidden = true;
    return;
  }
  tagList.hidden = false;
  for (const tag of tags) {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "tag-chip";
    chip.textContent = tag.label;
    chip.addEventListener("click", () => seekPlayhead?.(tag.timeMs));
    const remove = document.createElement("span");
    remove.textContent = "×";
    remove.title = t("globe.removeTag");
    remove.addEventListener("click", (event) => {
      event.stopPropagation();
      tags = tags.filter((t) => t.id !== tag.id);
      renderTags();
      maybeDrawProfile(true);
      window.dispatchEvent(new CustomEvent("flight-tags"));
    });
    chip.append(remove);
    tagList.append(chip);
  }
}

function renderHud(): void {
  if (!flight || !trim) return;
  const sample = sampleAt(flight, cursorMs);
  const p = sample.point;
  const altEl = document.querySelector("#stat-alt")!;
  if (p.positionAlt != null && !isGeoidReady() && Math.abs(p.alt - p.positionAlt) < 0.5) {
    altEl.textContent = `${Math.round(p.positionAlt)} m ${t("globe.altEllip")}`;
  } else {
    altEl.textContent = `${Math.round(p.alt)} m`;
  }
  document.querySelector("#stat-spd")!.textContent = `${(p.speedMps * 3.6).toFixed(0)} km/h`;
  document.querySelector("#stat-vario")!.textContent = `${p.varioMps >= 0 ? "+" : ""}${p.varioMps.toFixed(1)} m/s`;
  document.querySelector("#stat-dist")!.textContent = `${(p.distanceM / 1000).toFixed(1)} km`;
  document.querySelector("#stat-time")!.textContent = formatDuration(p.time - trim.startMs);
  document.querySelector("#stat-utc")!.textContent = formatClock(p.time);
  const accRow = document.querySelector<HTMLElement>("#hud-acc-row")!;
  const accEl = document.querySelector<HTMLElement>("#stat-acc")!;
  if (p.accuracyM != null && Number.isFinite(p.accuracyM)) {
    accRow.hidden = false;
    accEl.textContent = `±${Math.round(p.accuracyM)} m`;
  } else {
    accRow.hidden = true;
    accEl.textContent = "—";
  }
  hud.classList.toggle("hud-low-accuracy", (p.accuracyM ?? 0) > ACC_DIM_M);
  syncTelemetryUi();
  maybeDrawProfile(false);
}

let lastProfileAt = 0;

function maybeDrawProfile(force: boolean): void {
  const now = performance.now();
  if (!force && now - lastProfileAt < 150) return;
  lastProfileAt = now;
  drawProfile();
}

// Trim stats only change when the flight or trim changes, so cache them
// instead of re-filtering the whole track on every animation frame.
function refreshTrimStats(): void {
  if (!flight || !trim) return;
  const stats = rangeStats(flight, trim);
  summaryEl.textContent = `${(stats.distanceM / 1000).toFixed(1)} km · ${formatDuration(stats.durationMs)} · ${Math.round(stats.maxAlt)} m ${t("globe.summaryMax")}`;
}

function isMobileLayout(): boolean {
  return window.matchMedia("(max-width: 1023px)").matches;
}

function layoutHud(): void {
  if (isMobileLayout()) {
    hudToggle.hidden = true;
    return;
  }
  if (hud.hidden) {
    hudToggle.hidden = true;
    document.body.classList.remove("hud-clipped", "hud-rows-1", "hud-rows-2", "hud-open");
    hudToggle.setAttribute("aria-expanded", "false");
    return;
  }

  const expanded = document.body.classList.contains("hud-open");
  document.body.classList.remove("hud-clipped", "hud-rows-1", "hud-rows-2");

  const cell = hud.querySelector(".hud-stat");
  if (!cell) return;

  const row = cell.getBoundingClientRect().height;
  const gap = Number.parseFloat(getComputedStyle(hud).rowGap) || 8;
  const available = transport.getBoundingClientRect().top - hud.getBoundingClientRect().top - 44;
  const rowsFit = Math.max(0, Math.floor((available + gap) / (row + gap)));

  if (rowsFit >= 3) {
    hudToggle.hidden = true;
    document.body.classList.remove("hud-open");
    hudToggle.setAttribute("aria-expanded", "false");
    return;
  }

  hudToggle.hidden = false;
  document.body.classList.add("hud-clipped");
  document.body.classList.add(rowsFit <= 1 ? "hud-rows-1" : "hud-rows-2");
  if (expanded) document.body.classList.add("hud-open");
  hudToggle.setAttribute("aria-expanded", String(expanded));
}

function hitHandle(x: number, width: number): "start" | "end" | null {
  if (!flight || !trim) return null;
  const pad = 10;
  const startX = xForTime(trim.startMs, width, pad);
  const endX = xForTime(trim.endMs, width, pad);
  if (Math.abs(x - startX) <= HANDLE) return "start";
  if (Math.abs(x - endX) <= HANDLE) return "end";
  return null;
}

async function boot(): Promise<void> {
  let loadingHomeDemo = false;
  let demoShown = false;
  let framedPublic = false;
  let lastPublic: PublicTrailFlight[] = [];

  syncTelemetryUi();
  setGlobeLoading(true);
  globeBootError.hidden = true;

  const authReady = loadGlobeAuthSession({ getAuth }).then((result) => {
    auth = result.auth;
    session = result.session;
    syncAuthUi();
    return result;
  });

  const i18nReady = bootI18n({ persistUser: true }).then(() => {
    refreshGlobeChrome();
  });

  const skipGlobe = import.meta.env.VITE_E2E_SKIP_GLOBE === "1";
  const viewerReady: Promise<FlightViewer> = skipGlobe
    ? Promise.resolve(createE2eFlightViewer())
    : import("./viz/viewer").then((m) => m.createFlightViewer(cesiumContainer));

  await i18nReady;
  const liveRouteEarly = parseLivePath(window.location.pathname);
  if (liveRouteEarly.sessionId) {
    nameEl.textContent = t("globe.liveSession");
    setStatus(null);
  } else {
    setStatus(t("globe.preparingGlobe"));
  }
  const viewer: FlightViewer = await viewerReady;
  if (!liveRouteEarly.sessionId) {
    setStatus(null);
  }
  if (e2eGlobeHooksEnabled()) {
    window.__fvE2e = {
      globePainted: false,
      getPerfCommands: () => viewer.getPerfStats().commands,
      getAircraftPosition: () => viewer.getAircraftPosition(),
    } satisfies FvE2eSurface;
  }

  if (new URLSearchParams(window.location.search).has("perf")) {
    const overlay = document.createElement("div");
    overlay.id = "perf-overlay";
    document.body.append(overlay);
    let frames = 0;
    let lastT = performance.now();
    const update = () => {
      frames += 1;
      const now = performance.now();
      if (now - lastT >= 500) {
        const stats = viewer.getPerfStats();
        const fps = (frames * 1000) / (now - lastT);
        overlay.textContent =
          `${fps.toFixed(0)} fps · ${(1000 / Math.max(1, fps)).toFixed(1)} ms · ` +
          `${stats.commands} cmds · ${(stats.triangles / 1000).toFixed(0)}k tris · ` +
          `${pathMode} · ${follow ? "follow" : "free"} · ${playing ? `play ${playSpeed}x` : "paused"} · ` +
          `q${stats.quality} · ${stats.farKm ? `far${stats.farKm.toFixed(0)}km` : "far∞"} · ` +
          `${stats.tilesLoaded ? "tiles ready" : "tiles loading"}`;
        frames = 0;
        lastT = now;
      }
      requestAnimationFrame(update);
    };
    requestAnimationFrame(update);
  }

  applyTrim = async (fly = true) => {
    if (!flight || !trim) return;
    trim = clampTrim(flight, trim);
    cursorMs = Math.min(Math.max(cursorMs, trim.startMs), trim.endMs);
    await viewer.setTrim(trim, fly);
    viewer.setSample(sampleAt(flight, cursorMs), false);
    refreshTrimStats();
    renderHud();
  };

  seekPlayhead = (timeMs: number) => {
    if (!flight || !trim) return;
    const endCap = liveRuntime?.playCap() ?? trim.endMs;
    cursorMs = Math.min(Math.max(timeMs, trim.startMs), Math.min(trim.endMs, endCap));
    playing = false;
    syncPlayLabel();
    viewer.seekSample(sampleAt(flight, cursorMs), follow);
    liveRuntime?.onScrub();
    renderHud();
  };

  viewer.setOnTagPick((timeMs) => seekPlayhead?.(timeMs));

  window.addEventListener("flight-tags", () => viewer.setTags(tags));

  function stopHomeFeed(): void {
    homeFeed?.stop();
    homeFeed = null;
    homeFeedActive = false;
    lastPublic = [];
    framedPublic = false;
    viewer.clearPublicTrails();
    syncLowAltControl();
  }

  function showPublicFlights(flights: PublicTrailFlight[]): void {
    playing = false;
    syncPlayLabel();
    flight = null;
    trim = null;
    trackText = "";
    document.body.classList.remove("globe-missing-flight");
    globeEmpty.hidden = true;
    setDemoSample(false);
    setGlobeLoading(false);
    viewer.setPublicTrails(
      flights.map((item) => ({
        id: item.flightId,
        tail: item.tail,
        tailSource: item.tailSource,
        points: item.points,
      })),
      { fly: !framedPublic },
    );
    framedPublic = true;
    nameEl.textContent = flights.length === 1 ? flights[0]!.tail : t("globe.liveNearby");
    summaryEl.textContent = "";
    setStatus(null);
    syncTelemetryUi();
  }

  async function loadDemoFlight(): Promise<void> {
    loadingHomeDemo = true;
    try {
      viewer.clearPublicTrails();
      if (await loadFromSlug("vuelo-5")) {
        setDemoSample(true);
        return;
      }
      const res = await fetch(SAMPLE_URL);
      if (!res.ok) throw new Error("Could not load sample flight");
      await loadText(await res.text(), "vuelo5.gpx", { slug: "vuelo-5", demoSample: true });
    } catch (error) {
      console.error("[globe] initial flight load failed:", error);
      setGlobeLoading(false);
      setStatus(friendlyErrorMessage(error, "globe.couldNotLoadFlight"), { error: true });
    } finally {
      loadingHomeDemo = false;
    }
  }

  function startHomeFeed(): void {
    if (homeFeed) return;
    homeFeedActive = true;
    syncLowAltControl();
    homeFeed = startHomePublicFeed({
      signedIn: () => isGlobeSignedIn(session, auth),
      lowAltitude: () => Boolean(lowAltInput?.checked),
      locate: () => readBrowserCenter(),
      onDraw: (flights) => {
        lastPublic = flights;
        demoShown = false;
        showPublicFlights(flights);
      },
      onDemo: () => {
        if (demoShown) return;
        demoShown = true;
        lastPublic = [];
        framedPublic = false;
        void loadDemoFlight();
      },
    });
  }

  async function loadParsed(
    next: Flight,
    text: string,
    opts?: { trim?: TrimRange; tags?: FlightTag[]; slug?: string; demoSample?: boolean },
  ): Promise<void> {
    if (!loadingHomeDemo && homeFeedActive) stopHomeFeed();
    flight = next;
    trackText = text;
    if (opts?.slug) slugInput.value = opts.slug;
    tags = opts?.tags ?? [];
    trim = clampTrim(next, opts?.trim ?? fullRange(next));
    cursorMs = trim.startMs;
    playing = false;
    syncPlayLabel();
    nameEl.textContent = next.name;
    document.body.classList.remove("globe-missing-flight");
    globeEmpty.hidden = true;
    setDemoSample(Boolean(opts?.demoSample));
    await viewer.setFlight(next, colorMode, trim);
    viewer.setTags(tags);
    renderTags();
    refreshTrimStats();
    renderHud();
    setGlobeLoading(false);
    setStatus(null);
    viewer.setSample(sampleAt(next, cursorMs), false);
  }

  async function loadText(
    text: string,
    fileName: string,
    opts?: { trim?: TrimRange; tags?: FlightTag[]; slug?: string; demoSample?: boolean },
  ): Promise<void> {
    setStatus(t("globe.parsingTrack"));
    await loadParsed(await parseFlight(text, fileName), text, opts);
  }

  function tick(now: number): void {
    if (playing && flight && trim) {
      const dt = lastFrame ? now - lastFrame : 16;
      const endCap = liveRuntime?.playCap() ?? trim.endMs;
      cursorMs = Math.min(endCap, trim.endMs, cursorMs + dt * playSpeed);
      if (cursorMs >= Math.min(trim.endMs, endCap)) {
        playing = false;
        syncPlayLabel();
        viewer.flyOverview();
      } else {
        viewer.setSample(sampleAt(flight, cursorMs), follow);
      }
      renderHud();
    }
    liveRuntime?.tickFollow();
    lastFrame = now;
    sampleQuality(now, playing || globeInteracting);
    requestAnimationFrame(tick);
  }

  // Feed the viewer's auto quality governor a 2s rolling fps, only while the
  // globe is actively rendering (playback or camera interaction).
  let qualityFrames = 0;
  let qualityWindowStart = 0;
  let globeInteracting = false;

  function sampleQuality(now: number, active: boolean): void {
    if (!active) {
      qualityFrames = 0;
      qualityWindowStart = now;
      return;
    }
    if (!qualityWindowStart) qualityWindowStart = now;
    qualityFrames += 1;
    if (now - qualityWindowStart >= 2000) {
      const fps = (qualityFrames * 1000) / Math.max(1, now - qualityWindowStart);
      viewer.stepQuality(fps);
      qualityFrames = 0;
      qualityWindowStart = now;
    }
  }

  const globePointers = new Set<number>();
  let chromeTap: ChromeTap | null = null;

  cesiumContainer.addEventListener(
    "pointerdown",
    (event) => {
      const onGlobe =
        event.target === event.currentTarget || Boolean((event.target as Element).closest(".cesium-widget"));
      if (!onGlobe) return;
      chromeTap = nextChromeTap(chromeTap, globePointers.size, event, performance.now());
      globePointers.add(event.pointerId);
      globeInteracting = globePointers.size > 0;
    },
    true,
  );

  function endGlobePointer(event: PointerEvent): void {
    if (globePointers.delete(event.pointerId)) {
      globeInteracting = globePointers.size > 0;
    }
  }

  function endGlobePointerChrome(event: PointerEvent): void {
    endGlobePointer(event);
    const tap = chromeTap;
    if (tap?.pointerId === event.pointerId) chromeTap = null;
    if (!shouldToggleChrome(tap, event, performance.now())) return;
    const hidden = document.body.classList.toggle("chrome-hidden");
    chromeRestore.hidden = !hidden;
  }

  function cancelChromeTap(event: PointerEvent): void {
    endGlobePointer(event);
    if (chromeTap?.pointerId === event.pointerId) chromeTap = null;
  }

  window.addEventListener("pointerup", endGlobePointerChrome, true);
  window.addEventListener("pointercancel", cancelChromeTap, true);

  chromeRestore.addEventListener("click", () => {
    document.body.classList.remove("chrome-hidden");
    chromeRestore.hidden = true;
  });

  hudGrid.addEventListener("click", () => {
    if (!isMobileLayout()) return;
    const open = document.body.classList.toggle("hud-strip-expanded");
    hudGrid.setAttribute("aria-expanded", String(open));
  });

  playButton.addEventListener("click", () => {
    if (!flight || !trim) return;
    if (cursorMs >= trim.endMs || cursorMs < trim.startMs) cursorMs = trim.startMs;
    playing = !playing;
    syncPlayLabel();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-path-mode]").forEach((button) => {
    button.addEventListener("click", () => {
      pathMode = button.dataset.pathMode as PathMode;
      document.querySelectorAll("[data-path-mode]").forEach((el) => el.classList.toggle("active", el === button));
      if (flight) viewer.setPathMode(pathMode, cursorMs);
    });
  });

  followButton.addEventListener("click", () => {
    follow = !follow;
    followButton.setAttribute("aria-pressed", String(follow));
    if (!flight || !trim) return;
    const sample = sampleAt(flight, cursorMs);
    if (follow) {
      viewer.captureFollowFromCamera(sample);
      viewer.setSample(sample, true);
    } else {
      viewer.unlockFollow();
    }
  });

  function setFileOpen(open: boolean): void {
    filePanel.hidden = !open;
    fileButton.setAttribute("aria-expanded", String(open));
    document.body.classList.toggle("file-open", open);
  }

  function setTagsOpen(open: boolean): void {
    tagsPanel.hidden = !open;
    tagsButton.setAttribute("aria-expanded", String(open));
    document.body.classList.toggle("tags-open", open);
    layoutHud();
  }

  function setMoreOpen(open: boolean): void {
    morePanel.hidden = !open;
    moreButton.setAttribute("aria-expanded", String(open));
    document.body.classList.toggle("more-open", open);
    if (open) resizeProfile();
    layoutHud();
    if (open) focusFirstMenuItem(morePanel);
  }

  const disclosureMenus: GlobeDisclosureMenu[] = [
    {
      trigger: fileButton,
      panel: filePanel,
      isOpen: () => !filePanel.hidden,
      setOpen: setFileOpen,
    },
    {
      trigger: tagsButton,
      panel: tagsPanel,
      isOpen: () => !tagsPanel.hidden,
      setOpen: setTagsOpen,
    },
    {
      trigger: moreButton,
      panel: morePanel,
      isOpen: () => !morePanel.hidden,
      setOpen: setMoreOpen,
    },
  ];
  bindGlobeDisclosureMenus(disclosureMenus);

  fileButton.addEventListener("click", () => {
    const open = filePanel.hidden;
    setFileOpen(open);
    if (open) {
      closeOtherDisclosureMenus(disclosureMenus, disclosureMenus[0]!);
      focusFirstMenuItem(filePanel);
    }
  });

  document.querySelector("#btn-library")?.addEventListener("click", () => {
    setFileOpen(false);
    setMoreOpen(false);
    setTagsOpen(false);
  });

  tagsButton.addEventListener("click", () => {
    const open = tagsPanel.hidden;
    setTagsOpen(open);
    if (open) {
      closeOtherDisclosureMenus(disclosureMenus, disclosureMenus[1]!);
      focusFirstMenuItem(tagsPanel);
    }
  });

  moreButton.addEventListener("click", () => {
    const open = morePanel.hidden;
    setMoreOpen(open);
    if (open) {
      closeOtherDisclosureMenus(disclosureMenus, disclosureMenus[2]!);
    }
  });

  emptyLibraryBtn.addEventListener("click", () => {
    globeEmpty.hidden = true;
    document.body.classList.remove("globe-missing-flight");
    library?.setOpen(true);
  });

  emptyFileBtn.addEventListener("click", () => {
    globeEmpty.hidden = true;
    document.body.classList.remove("globe-missing-flight");
    setFileOpen(true);
    focusFirstMenuItem(filePanel);
  });

  hudToggle.addEventListener("click", () => {
    const open = !document.body.classList.contains("hud-open");
    document.body.classList.toggle("hud-open", open);
    hudToggle.setAttribute("aria-expanded", String(open));
  });

  telemetryToggle.addEventListener("click", () => {
    toggleTelemetry();
  });

  document.addEventListener("pointerdown", (event) => {
    if (!filePanel.hidden && !fileMenu.contains(event.target as Node)) setFileOpen(false);
  });

  overviewButton.addEventListener("click", () => {
    follow = false;
    followButton.setAttribute("aria-pressed", "false");
    viewer.unlockFollow();
    viewer.flyOverview();
  });

  document.querySelectorAll<HTMLButtonElement>("[data-follow-mode]").forEach((button) => {
    button.addEventListener("click", () => {
      const mode = button.dataset.followMode as "fixed" | "relative";
      viewer.setFollowMode(mode);
      document.querySelectorAll("[data-follow-mode]").forEach((el) => el.classList.toggle("active", el === button));
    });
  });

  speedSelect.addEventListener("change", () => {
    playSpeed = Number(speedSelect.value);
  });

  skipButton.addEventListener("click", async () => {
    if (!flight) return;
    trim = suggestTrim(flight);
    await applyTrim?.(true);
  });

  startHereButton.addEventListener("click", async () => {
    if (!flight || !trim) return;
    trim = clampTrim(flight, { startMs: cursorMs, endMs: trim.endMs });
    await applyTrim?.(false);
  });

  endHereButton.addEventListener("click", async () => {
    if (!flight || !trim) return;
    trim = clampTrim(flight, { startMs: trim.startMs, endMs: cursorMs });
    await applyTrim?.(false);
  });

  tagButton.addEventListener("click", () => {
    setTagsOpen(true);
    tagLabel.value = "";
    tagDialog.showModal();
    tagLabel.focus();
  });

  tagForm.addEventListener("submit", (event) => {
    const submitter = (event as SubmitEvent).submitter as HTMLButtonElement | null;
    if (submitter?.value === "cancel" || !flight) return;
    const label = tagLabel.value.trim();
    if (!label) return;
    tags = [...tags, { id: newTagId(), timeMs: cursorMs, label }].sort((a, b) => a.timeMs - b.timeMs);
    renderTags();
    maybeDrawProfile(true);
    viewer.setTags(tags);
  });

  logoutButton.addEventListener("click", async () => {
    await logout();
    auth = { authenticated: false, configured: auth.configured, canManageLibrary: false };
    syncAuthUi();
    library?.setOpen(false);
  });

  shareButton.addEventListener("click", async () => {
    if (!flight || !trim) return;
    if (!auth.canManageLibrary) {
      // Silent no-op if authenticated but cannot manage library
      if (!auth.authenticated) {
        setStatus(t("globe.logInToSave"));
      }
      return;
    }
    const slug = normalizeSlug(slugInput.value);
    if (!isValidSlug(slug)) {
      setStatus(t("globe.invalidSlug"));
      window.setTimeout(() => setStatus(null), 2400);
      return;
    }
    try {
      shareButton.disabled = true;
      const saved = await saveFlight({
        slug,
        name: flight.name,
        fileName: flight.fileName,
        trimStartMs: trim.startMs,
        trimEndMs: trim.endMs,
        tags,
        track: trackText,
      });
      slugInput.value = saved.slug;
      const url = shareUrl(saved.slug);
      history.replaceState({ slug: saved.slug }, "", `/${saved.slug}`);
      library?.setCurrentSlug(saved.slug);
      await library?.refresh();
      await navigator.clipboard.writeText(url);
      setStatus(t("globe.copiedLink", { url }));
      window.setTimeout(() => setStatus(null), 2400);
    } catch (error) {
      console.error("[globe] saveFlight failed:", error);
      setStatus(friendlyErrorMessage(error, "globe.couldNotSave"));
    } finally {
      shareButton.disabled = false;
    }
  });

  function syncColorModeUi(): void {
    document.querySelectorAll<HTMLElement>("[data-mode]").forEach((el) => {
      el.classList.toggle("active", el.dataset.mode === colorMode);
    });
  }

  document.querySelectorAll<HTMLButtonElement>("[data-mode]").forEach((button) => {
    button.addEventListener("click", async () => {
      colorMode = button.dataset.mode as ColorMode;
      syncColorModeUi();
      if (flight) await viewer.setColorMode(colorMode);
    });
  });

  async function previewLocal(file: File): Promise<void> {
    history.replaceState(null, "", "/");
    slugInput.value = slugFromFileName(file.name);
    library?.setCurrentSlug(null);
    await loadText(await file.text(), file.name);
  }

  fileInput.addEventListener("change", async () => {
    const file = fileInput.files?.[0];
    fileInput.value = "";
    if (!file) return;
    try {
      await previewLocal(file);
      setFileOpen(false);
    } catch (error) {
      console.error("[globe] previewLocal failed:", error);
      setStatus(friendlyErrorMessage(error, "globe.couldNotParseTrack"));
    }
  });

  window.addEventListener("dragover", (event) => event.preventDefault());
  window.addEventListener("drop", async (event) => {
    event.preventDefault();
    const files = [...(event.dataTransfer?.files ?? [])].filter(isTrackFile);
    if (!files.length) return;
    if (files.length > 1 || library?.isOpen()) {
      if (!auth.authenticated) {
        window.location.href = loginUrl();
        return;
      }
      if (!auth.canManageLibrary) {
        // Signed in but cannot manage library - silent no-op
        return;
      }
      library?.setOpen(true);
      await library?.saveFiles(files);
      return;
    }
    try {
      await previewLocal(files[0]);
    } catch (error) {
      console.error("[globe] drop previewLocal failed:", error);
      setStatus(friendlyErrorMessage(error, "globe.couldNotParseTrack"));
    }
  });

  profile.addEventListener("pointerdown", (event) => {
    if (!flight || !trim) return;
    const rect = profile.getBoundingClientRect();
    const x = event.clientX - rect.left;
    drag = hitHandle(x, rect.width) ?? "seek";
    profile.setPointerCapture(event.pointerId);
    if (drag === "seek") {
      const endCap = liveRuntime?.playCap() ?? trim.endMs;
      cursorMs = Math.min(timeForX(x, rect.width, 10), endCap);
      viewer.setSample(sampleAt(flight, cursorMs), follow);
      liveRuntime?.onScrub();
      renderHud();
    }
  });

  profile.addEventListener("pointermove", (event) => {
    if (!drag || !flight || !trim) return;
    const rect = profile.getBoundingClientRect();
    const t = timeForX(event.clientX - rect.left, rect.width, 10);
    if (drag === "start") trim = clampTrim(flight, { startMs: t, endMs: trim.endMs });
    if (drag === "end") trim = clampTrim(flight, { startMs: trim.startMs, endMs: t });
    if (drag === "seek") {
      const endCap = liveRuntime?.playCap() ?? trim.endMs;
      cursorMs = Math.min(t, endCap);
      viewer.setSample(sampleAt(flight, cursorMs), follow);
      liveRuntime?.onScrub();
    } else {
      refreshTrimStats();
    }
    renderHud();
  });

  profile.addEventListener("pointerup", async () => {
    const was = drag;
    drag = null;
    if (was === "start" || was === "end") await applyTrim?.(true);
  });

  window.addEventListener("keydown", (event) => {
    if (shouldHandleShortcut(event)) {
      event.preventDefault();
      toggleTelemetry();
      return;
    }
    if (!shouldHandlePlaybackShortcut(event)) return;
    if (event.code === "Space" || event.key === " ") {
      event.preventDefault();
      playButton.click();
      return;
    }
    if (event.key === "t" || event.key === "T") tagButton.click();
  });

  window.addEventListener("popstate", () => {
    const live = parseLivePath(window.location.pathname);
    if (live.sessionId) {
      stopHomeFeed();
      void liveRuntime?.startSession(live.sessionId);
      return;
    }
    if (live.listOnly) {
      stopHomeFeed();
      void liveRuntime?.startList();
      return;
    }
    const slug = pathSlug();
    if (slug) {
      stopHomeFeed();
      void loadFromSlug(slug);
      return;
    }
    if (!homeFeedActive) startHomeFeed();
  });

  window.addEventListener("resize", () => {
    viewer.resize();
    resizeProfile();
    layoutHud();
  });
  resizeProfile();
  requestAnimationFrame(tick);

  async function loadFromLocalId(id: string): Promise<boolean> {
    try {
      const stored = await getLocalFlight(id);
      if (!stored) return false;
      history.replaceState({ slug: stored.id }, "", `/${stored.id}`);
      await loadText(stored.track, stored.fileName, {
        slug: stored.id,
        trim: { startMs: stored.trimStartMs, endMs: stored.trimEndMs },
        tags: stored.tags ?? [],
      });
      nameEl.textContent = stored.name;
      library?.setCurrentSlug(stored.id);
      return true;
    } catch {
      return false;
    }
  }

  async function loadFromSlug(slug: string): Promise<boolean> {
    if (isLocalSlug(slug)) return loadFromLocalId(slug);
    try {
      const stored = await getFlight(slug);
      if (!stored) return false;
      history.replaceState({ slug: stored.slug }, "", `/${stored.slug}`);
      const storedTrim =
        stored.trimStartMs != null && stored.trimEndMs != null
          ? { startMs: stored.trimStartMs, endMs: stored.trimEndMs }
          : undefined;
      await loadText(stored.track, stored.fileName, {
        slug: stored.slug,
        trim: storedTrim,
        tags: stored.tags ?? [],
      });
      nameEl.textContent = stored.name;
      library?.setCurrentSlug(stored.slug);
      return true;
    } catch {
      return false;
    }
  }

  await authReady;
  syncAuthUi();

  liveRuntime = createLiveRuntime({
    viewer,
    getAuth: () => auth,
    getFlight: () => flight,
    setFlight: (next) => {
      flight = next;
    },
    getTrim: () => trim,
    setTrim: (next) => {
      trim = next;
    },
    getCursor: () => cursorMs,
    setCursor: (ms) => {
      cursorMs = ms;
    },
    isFollow: () => follow,
    getFollowingLive: () => liveFollowing,
    setFollowingLive: (v) => {
      liveFollowing = v;
    },
    setPlaying: (v) => {
      playing = v;
    },
    syncPlayLabel: () => {
      syncPlayLabel();
    },
    applyTrim: async (fly) => applyTrim?.(fly),
    afterSeek: () => {
      maybeDrawProfile(true);
      renderHud();
    },
    refreshHud: () => renderHud(),
    refreshProfile: () => maybeDrawProfile(true),
    setStatus,
    setFlightName: (text) => {
      nameEl.textContent = text;
    },
    enableFollow: () => {
      follow = true;
      followButton.setAttribute("aria-pressed", "true");
    },
    refreshLibrary: async () => library?.refresh(),
    getColorMode: () => colorMode,
    loadRecording: async (track, fileName, nextTrim, name, localId) => {
      liveRuntime?.stop();
      document.body.classList.remove("live-session");
      await loadText(track, fileName, { trim: nextTrim, slug: localId });
      nameEl.textContent = name;
      library?.setCurrentSlug(localId ?? null);
    },
  });

  library = mountLibrary({
    getAuth: () => auth,
    isSignedIn: () => isGlobeSignedIn(session, auth),
    currentSlug: () => pathSlug() || slugInput.value || null,
    onOpenFlight: async (slug) => {
      const ok = await loadFromSlug(slug);
      if (!ok) setStatus(t("globe.couldNotOpen"));
    },
    onRenamed: (from, to) => {
      if (slugInput.value === from || pathSlug() === from) {
        slugInput.value = to.slug;
        nameEl.textContent = to.name;
        history.replaceState({ slug: to.slug }, "", `/${to.slug}`);
      }
      library?.setCurrentSlug(pathSlug() || to.slug);
    },
    onDeleted: (slug) => {
      if (slugInput.value === slug || pathSlug() === slug) {
        history.replaceState(null, "", "/");
      }
      library?.setCurrentSlug(pathSlug());
    },
    setStatus,
  });
  syncAuthUi();

  document.querySelector<HTMLButtonElement>("#btn-lang")!.addEventListener("click", () => {
    const next = getLocale() === "es" ? "en" : "es";
    void setLocale(next, { persistUser: auth.authenticated }).then(() => {
      refreshGlobeChrome();
      liveRuntime?.onLocale();
      if (lastPublic.length > 0) showPublicFlights(lastPublic);
    });
  });

  lowAltInput?.addEventListener("change", () => {
    writeLowAltPref(sessionStorage, Boolean(lowAltInput.checked));
    void homeFeed?.refresh();
  });

  const liveRoute = parseLivePath(window.location.pathname);
  if (auth.authenticated && !liveRoute.sessionId && !liveRoute.listOnly) {
    library.setOpen(true);
  }

  // Initialize admin QR overlay (only if elements exist)
  if (adminQrButton) {
    initGlobeAdminQr({
      btnAdminQrSelector: "#btn-admin-qr",
      overlaySelector: "#admin-qr-overlay",
      qrImgSelector: "#admin-qr-img",
      statusSelector: "#admin-qr-status",
      minimizeBtnSelector: "#admin-qr-minimize",
      resizeHandleSelector: "#admin-qr-resize",
      pillSelector: "#admin-qr-pill",
      cesiumContainerSelector: "#cesiumContainer",
    });
  }

  if (liveRoute.sessionId) {
    await liveRuntime.startSession(liveRoute.sessionId);
    return;
  }
  if (liveRoute.listOnly) {
    document.querySelector<HTMLButtonElement>("#btn-live-sessions")!.hidden = false;
    await liveRuntime.startList();
    return;
  }

  try {
    const slug = pathSlug();
    if (slug) {
      if (await loadFromSlug(slug)) return;
      showMissingFlight();
      refreshGlobeChrome();
      return;
    }
    startHomeFeed();
  } catch (error) {
    console.error("[globe] initial flight load failed:", error);
    setGlobeLoading(false);
    setStatus(friendlyErrorMessage(error, "globe.couldNotLoadFlight"), { error: true });
  }
}

async function runBoot(): Promise<void> {
  const watchdog = startGlobeLoadingWatchdog({
    isLoading: isGlobeLoadingVisible,
    onStall: () => reportGlobeBootFailure("stall"),
  });
  const removeListeners = installGlobeBootFailureListeners({
    shouldHandle: () => !bootFailureShown && (isGlobeLoadingVisible() || !bootFinished),
    onFailure: (kind, reason) => {
      watchdog.clear();
      reportGlobeBootFailure(kind, reason);
    },
  });
  try {
    await boot();
    bootFinished = true;
    watchdog.clear();
    if (!isGlobeLoadingVisible()) {
      removeListeners();
    }
  } catch (error) {
    watchdog.clear();
    reportGlobeBootFailure("error", error);
  }
}

void runBoot();
