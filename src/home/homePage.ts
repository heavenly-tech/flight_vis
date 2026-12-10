import { getAuth, getFlight, listFlights, uploadFlights, type FlightListItem } from "../api";
import { mountAppShell, loadAppShellState, type AppShellState } from "../design/appShell";
import { wireSkipLink } from "../design/pageShell";
import {
  findSoleAutoActivateMembershipId,
  type AccountMembership,
  type AccountMeResponse,
} from "../entrar/misClubs";
import { startClubPage } from "../club/i18nPage";
import { parsePublicMapPayload, renderClubTileMap, type PublicMapAircraft } from "../club/tileMapRenderer";
import { parseTrailsPayload } from "../club/liveTrail";
import { createFlightViewer } from "../viz/viewer";
import { apiErrorMessage, applyI18nDocument, t } from "../i18n/index";
import { isTrackFile } from "../library";
import {
  DEMO_FLIGHT_SLUG,
  isDemoFlightSlug,
  readDemoFlightVisible,
  writeDemoFlightVisible,
} from "./demoFlight";
import { parseFlight } from "../track/parse";

const MODE_KEY = "fv-home-map-mode";
type HomeMode = "live" | "library";

function readMode(): HomeMode {
  const v = localStorage.getItem(MODE_KEY);
  return v === "library" ? "library" : "live";
}

function writeMode(mode: HomeMode): void {
  localStorage.setItem(MODE_KEY, mode);
}

async function fetchAccountMe(): Promise<AccountMeResponse | null> {
  const res = await fetch("/api/account/me", { credentials: "same-origin" });
  if (!res.ok) return null;
  return (await res.json()) as AccountMeResponse;
}

async function maybeAutoActivate(me: AccountMeResponse): Promise<AccountMeResponse> {
  const id = findSoleAutoActivateMembershipId(me.activeMembershipId, me.memberships ?? []);
  if (!id) return me;
  const sw = await fetch("/api/account/switch-club", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    credentials: "same-origin",
    body: JSON.stringify({ membershipId: id }),
  });
  if (!sw.ok) return me;
  return (await fetchAccountMe()) ?? me;
}

function activeMembership(me: AccountMeResponse): AccountMembership | null {
  const id = me.activeMembershipId ?? null;
  if (!id) return null;
  return (me.memberships ?? []).find((m) => m.id === id) ?? null;
}

function paintPending(membership: AccountMembership): void {
  const card = document.getElementById("home-empty-pending");
  const title = document.getElementById("home-pending-title");
  const steps = document.getElementById("home-pending-steps");
  if (!card || !title || !steps) return;
  const clubName = membership.name ?? membership.slug ?? t("club.login.unnamedClub");
  title.textContent = t("home.pendingTitle", { club: clubName });
  steps.replaceChildren(
  ...[
    { state: "done" as const, label: t("home.pendingStepSent") },
    { state: "current" as const, label: t("home.pendingStepReview") },
    { state: "future" as const, label: t("home.pendingStepReady") },
  ].map((step, i) => {
    const li = document.createElement("li");
    li.className = "home-step";
    const badge = document.createElement("span");
    badge.className = `home-step-index home-step-${step.state}`;
    badge.textContent = step.state === "done" ? "✓" : String(i + 1);
    const text = document.createElement("span");
    text.textContent = step.label;
    li.append(badge, text);
    return li;
  }),
  );
  card.hidden = false;
}

function setModeUi(mode: HomeMode): void {
  const tile = document.getElementById("home-map-tile");
  const globe = document.getElementById("home-map-globe");
  if (tile) tile.hidden = mode !== "live";
  if (globe) globe.hidden = mode !== "library";
  for (const btn of document.querySelectorAll<HTMLButtonElement>(".home-mode-btn")) {
    const on = btn.dataset.mode === mode;
    btn.classList.toggle("active", on);
    btn.setAttribute("aria-selected", on ? "true" : "false");
  }
  const seeAll = document.querySelector<HTMLAnchorElement>("#home-see-all");
  if (seeAll) {
    seeAll.href = mode === "library" ? "/" : "/club-pilot.html";
  }
  const panelTitle = document.getElementById("home-panel-title");
  if (panelTitle) panelTitle.hidden = mode === "library";
  const libraryHighlight = document.getElementById("home-library-highlight");
  if (libraryHighlight && mode === "live") libraryHighlight.hidden = true;
}

function sparklineSvg(): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 56 22");
  svg.classList.add("home-sparkline");
  const poly = document.createElementNS("http://www.w3.org/2000/svg", "polyline");
  poly.setAttribute("fill", "none");
  poly.setAttribute("stroke", "currentColor");
  poly.setAttribute("stroke-width", "1.6");
  poly.setAttribute("points", "0,16 8,12 16,14 24,8 32,10 40,4 48,6 56,2");
  svg.append(poly);
  return svg;
}

function renderFlightRows(
  list: HTMLElement,
  rows: { title: string; meta: string; extra?: string; href?: string; slug?: string }[],
  opts?: { onSelectSlug?: (slug: string) => void },
): void {
  list.replaceChildren(
    ...rows.map((row) => {
      const li = document.createElement("li");
      li.className = "home-flight-row";
      const left = document.createElement("div");
      const title = document.createElement("div");
      title.className = "home-flight-row-title";
      title.textContent = row.title;
      const meta = document.createElement("div");
      meta.className = "home-flight-meta";
      meta.textContent = row.meta;
      left.append(title, meta);
      const right = document.createElement("div");
      right.style.display = "flex";
      right.style.gap = "12px";
      right.style.alignItems = "center";
      right.append(sparklineSvg());
      if (row.extra) {
        const stats = document.createElement("div");
        stats.className = "home-flight-meta";
        stats.style.textAlign = "right";
        stats.textContent = row.extra;
        right.append(stats);
      }
      if (row.slug && opts?.onSelectSlug) {
        li.tabIndex = 0;
        li.addEventListener("click", () => opts.onSelectSlug!(row.slug!));
        li.addEventListener("keydown", (e) => {
          if (e.key === "Enter" || e.key === " ") opts.onSelectSlug!(row.slug!);
        });
      } else if (row.href) {
        const link = document.createElement("a");
        link.href = row.href;
        link.className = "visually-hidden";
        link.textContent = row.title;
        li.append(link);
        li.tabIndex = 0;
        li.addEventListener("click", () => {
          location.href = row.href!;
        });
        li.addEventListener("keydown", (e) => {
          if (e.key === "Enter" || e.key === " ") location.href = row.href!;
        });
      }
      li.append(left, right);
      return li;
    }),
  );
}

async function refreshLivePanel(shell: AppShellState, me: AccountMeResponse): Promise<void> {
  const list = document.getElementById("home-flight-list");
  if (!list) return;
  const active = activeMembership(me);
  if (!active || active.status !== "active") {
    list.replaceChildren();
    return;
  }
  try {
    const res = await fetch("/api/me/flights", { credentials: "same-origin" });
    if (!res.ok) return;
    const data = (await res.json()) as {
      flights: { id: string; tail: string; status: string }[];
    };
    const rows = (data.flights ?? []).slice(0, 5).map((f) => ({
      title: f.tail || t("flight.liveTitle"),
      meta: f.status === "active" ? t("flight.statusLive") : t("flight.statusReplay"),
      href:
        f.status === "active"
          ? `/club-flight.html?id=${encodeURIComponent(f.id)}`
          : `/${encodeURIComponent(f.id)}`,
    }));
    renderFlightRows(list, rows);
  } catch {
    /* ignore */
  }

  const mapEl = document.getElementById("home-map-tile");
  if (!mapEl) return;
  try {
    const [mapRes, trailsRes] = await Promise.all([
      fetch("/api/club/map", { credentials: "same-origin" }),
      fetch("/api/me/live-trails?layers=club", { credentials: "same-origin" }).catch(() => null),
    ]);
    if (!mapRes.ok) return;
    const payload = parsePublicMapPayload(await mapRes.json());
    const trails =
      trailsRes && trailsRes.ok
        ? parseTrailsPayload(await trailsRes.json().catch(() => null))
        : [];
    renderClubTileMap(mapEl, {
      base: payload.base,
      aircraft: payload.aircraft,
      trails,
      trailLineWidthPx: 3,
    });
    const badge = document.getElementById("home-live-badge");
    const countEl = document.getElementById("home-live-count");
    const clubEl = document.getElementById("home-live-club");
    const inAir = payload.aircraft.length;
    if (badge && countEl) {
      badge.hidden = inAir === 0;
      countEl.textContent = t("home.inAir", { count: String(inAir) });
    }
    if (clubEl) {
      clubEl.textContent = payload.clubName ? `· ${payload.clubName}` : "";
    }
    paintHud(payload.aircraft[0] ?? null);
    if (shell.role === "admin" && shell.pendingRequests > 0) {
      const attn = document.getElementById("home-admin-attention");
      const text = document.getElementById("home-admin-attention-text");
      if (attn && text) {
        attn.hidden = sessionStorage.getItem("fv-home-admin-dismiss") === "1";
        text.textContent = t("home.adminAttentionBody", { count: String(shell.pendingRequests) });
      }
    }
  } catch {
    /* ignore */
  }
}

function paintHud(ac: PublicMapAircraft | null): void {
  const hud = document.getElementById("home-hud");
  if (!hud) return;
  if (!ac || ac.lat == null || ac.lon == null) {
    hud.hidden = true;
    return;
  }
  hud.hidden = false;
  const alt = document.getElementById("home-hud-alt");
  const spd = document.getElementById("home-hud-spd");
  if (alt) alt.textContent = ac.tail ? `${ac.tail}` : "—";
  if (spd) spd.textContent = ac.pilotName ?? "—";
  const vari = document.getElementById("home-hud-vario");
  const time = document.getElementById("home-hud-time");
  if (vari) vari.textContent = "—";
  if (time) time.textContent = "—";
}

type LibraryRefreshCtx = {
  demoVisible: boolean;
  onSelectSlug: (slug: string) => void;
};

async function refreshLibraryPanel(listEl: HTMLElement, ctx: LibraryRefreshCtx): Promise<boolean> {
  const highlight = document.getElementById("home-library-highlight");
  const demoList = document.getElementById("home-demo-highlight-list");
  try {
    const items = await listFlights();
    const demoItem = items.find((f) => isDemoFlightSlug(f.slug)) ?? null;
    const hasDemo = demoItem != null;
    if (highlight) highlight.hidden = !hasDemo;

    if (hasDemo && demoItem && demoList) {
      if (ctx.demoVisible) {
        demoList.hidden = false;
        const meta = demoItem.updatedAt ? new Date(demoItem.updatedAt).toLocaleString() : "";
        renderFlightRows(
          demoList,
          [{ title: demoItem.name || demoItem.slug, meta, slug: demoItem.slug }],
          { onSelectSlug: ctx.onSelectSlug },
        );
      } else {
        demoList.hidden = true;
        demoList.replaceChildren();
      }
    }

    const rows = items
      .filter((f) => !isDemoFlightSlug(f.slug))
      .slice(0, 8)
      .map((f: FlightListItem) => ({
        title: f.name || f.slug,
        meta: f.updatedAt ? new Date(f.updatedAt).toLocaleString() : "",
        slug: f.slug,
      }));
    renderFlightRows(listEl, rows, { onSelectSlug: ctx.onSelectSlug });
    return hasDemo;
  } catch {
    listEl.replaceChildren();
    if (highlight) highlight.hidden = true;
    return false;
  }
}

function syncDemoToggleButton(visible: boolean): void {
  const toggle = document.querySelector<HTMLButtonElement>("#home-demo-toggle");
  if (!toggle) return;
  toggle.setAttribute("aria-pressed", visible ? "true" : "false");
  toggle.setAttribute("aria-label", t(visible ? "home.demoToggleAriaHide" : "home.demoToggleAriaShow"));
}

let globeViewer: Awaited<ReturnType<typeof createFlightViewer>> | null = null;
let globeLoadedSlug: string | null = null;
let livePollTimer: number | undefined;

async function ensureGlobe(): Promise<Awaited<ReturnType<typeof createFlightViewer>> | null> {
  if (globeViewer) return globeViewer;
  const container = document.getElementById("cesiumContainer");
  if (!container) return null;
  globeViewer = await createFlightViewer(container);
  return globeViewer;
}

async function unloadGlobe(): Promise<void> {
  if (globeViewer) {
    globeViewer.destroy();
    globeViewer = null;
    globeLoadedSlug = null;
  }
}

async function loadGlobeSlug(slug: string, opts?: { allowDemo?: boolean }): Promise<void> {
  const allowDemo = opts?.allowDemo ?? true;
  if (!allowDemo && isDemoFlightSlug(slug)) return;
  const viewer = await ensureGlobe();
  if (!viewer) return;
  if (globeLoadedSlug === slug) return;
  const stored = await getFlight(slug);
  if (!stored) return;
  const flight = await parseFlight(stored.track, stored.fileName);
  await viewer.setFlight(flight, "altitude");
  globeLoadedSlug = slug;
}

async function syncLibraryGlobe(demoVisible: boolean, preferredSlug?: string | null): Promise<void> {
  if (!demoVisible) {
    if (globeLoadedSlug && isDemoFlightSlug(globeLoadedSlug)) {
      await unloadGlobe();
    }
    if (preferredSlug && !isDemoFlightSlug(preferredSlug)) {
      await loadGlobeSlug(preferredSlug);
    }
    return;
  }
  await loadGlobeSlug(preferredSlug && !isDemoFlightSlug(preferredSlug) ? preferredSlug : DEMO_FLIGHT_SLUG);
}

async function boot(): Promise<void> {
  wireSkipLink("home-main");
  await startClubPage({ persistUser: true });
  applyI18nDocument(document);

  let me = await fetchAccountMe();
  if (!me) {
    location.replace(`/login?next=${encodeURIComponent("/home.html")}`);
    return;
  }
  me = await maybeAutoActivate(me);

  const shellState = await loadAppShellState();
  if (!shellState) {
    location.replace(`/login?next=${encodeURIComponent("/home.html")}`);
    return;
  }
  mountAppShell(shellState);

  const active = activeMembership(me);
  const memberships = me.memberships ?? [];
  const panel = document.getElementById("home-flight-panel");
  const uploadZone = document.getElementById("home-upload-zone");
  const pendingUpload = document.getElementById("home-pending-upload");
  const auth = await getAuth();
  const canUpload = auth.canManageLibrary;

  if (uploadZone) uploadZone.hidden = !canUpload;
  if (pendingUpload) pendingUpload.hidden = !canUpload;

  const noClubCard = document.getElementById("home-empty-noclub");
  if (!memberships.length) {
    if (noClubCard) noClubCard.hidden = false;
    if (panel) panel.hidden = true;
  } else if (active?.status === "pending") {
    paintPending(active);
    if (panel) panel.hidden = true;
  } else if (active?.status !== "active" && !memberships.some((m) => m.status === "active")) {
    if (noClubCard) noClubCard.hidden = false;
    if (panel) panel.hidden = true;
  } else {
    if (noClubCard) noClubCard.hidden = true;
    document.getElementById("home-empty-pending")!.hidden = true;
    if (panel) panel.hidden = false;
  }

  document.getElementById("home-admin-dismiss")?.addEventListener("click", () => {
    sessionStorage.setItem("fv-home-admin-dismiss", "1");
    const attn = document.getElementById("home-admin-attention");
    if (attn) attn.hidden = true;
  });

  const joinForm = document.getElementById("home-join-form") as HTMLFormElement | null;
  joinForm?.addEventListener("submit", async (e) => {
    e.preventDefault();
    const msg = document.getElementById("home-join-msg");
    const res = await fetch("/api/account/join", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      credentials: "same-origin",
      body: JSON.stringify(Object.fromEntries(new FormData(joinForm))),
    });
    if (msg) {
      msg.textContent = res.ok
        ? t("account.join.pending")
        : apiErrorMessage(((await res.json().catch(() => ({}))) as { error?: string }).error ?? "joinFailed");
    }
    if (res.ok) location.reload();
  });

  const accountId = me.account?.id?.trim() ?? null;
  let demoVisible = readDemoFlightVisible(accountId);
  syncDemoToggleButton(demoVisible);

  let mode = readMode();
  setModeUi(mode);
  const listEl = document.getElementById("home-flight-list")!;

  const libraryCtx = (): LibraryRefreshCtx => ({
    demoVisible,
    onSelectSlug: (slug) => {
      void loadGlobeSlug(slug, { allowDemo: demoVisible });
    },
  });

  document.getElementById("home-demo-toggle")?.addEventListener("click", () => {
    demoVisible = !demoVisible;
    writeDemoFlightVisible(accountId, demoVisible);
    syncDemoToggleButton(demoVisible);
    void (async () => {
      await syncLibraryGlobe(demoVisible);
      await refreshLibraryPanel(listEl, libraryCtx());
    })();
  });

  const applyMode = async (next: HomeMode): Promise<void> => {
    mode = next;
    writeMode(next);
    setModeUi(mode);
    if (livePollTimer != null) {
      window.clearInterval(livePollTimer);
      livePollTimer = undefined;
    }
    if (mode === "live") {
      await refreshLivePanel(shellState, me!);
      livePollTimer = window.setInterval(() => void refreshLivePanel(shellState, me!), 5000);
    } else {
      syncDemoToggleButton(demoVisible);
      await refreshLibraryPanel(listEl, libraryCtx());
      await syncLibraryGlobe(demoVisible);
    }
  };

  for (const btn of document.querySelectorAll<HTMLButtonElement>(".home-mode-btn")) {
    btn.addEventListener("click", () => {
      const next = btn.dataset.mode === "library" ? "library" : "live";
      void applyMode(next);
    });
  }

  const params = new URLSearchParams(location.search);
  if (params.get("upload") === "1" && canUpload) {
    document.getElementById("home-upload-input")?.click();
  }

  const uploadInput = document.querySelector<HTMLInputElement>("#home-upload-input");
  uploadInput?.addEventListener("change", async () => {
    const files = [...(uploadInput.files ?? [])].filter(isTrackFile);
    if (!files.length) return;
    const status = document.getElementById("home-panel-status");
    if (status) {
      status.hidden = false;
      status.textContent = t("common.loading");
    }
    try {
      const reads = await Promise.all(
        files.map(async (file) => ({
          fileName: file.name,
          track: await file.text(),
          name: file.name.replace(/\.(igc|gpx)$/i, ""),
        })),
      );
      await uploadFlights(reads);
      if (status) status.textContent = t("globe.uploadSaved");
      void applyMode("library");
    } catch (err) {
      if (status) status.textContent = err instanceof Error ? err.message : t("api.genericError");
    }
  });

  await applyMode(mode);
}

void boot();