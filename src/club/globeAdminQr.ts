import { t } from "../i18n/index";

export const CHECKIN_STEP_SEC = 30;
export const ADMIN_PHONE_QR_TIMEOUT_MS = 60_000;
const CONSUME_POLL_GRACE_MS = 8_000;

export const MIN_OVERLAY_SIZE = 160;
export const MAX_OVERLAY_SIZE = 1000;

const STORAGE_KEY = "fv.globeAdminQr.rect";

export interface OverlayRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export function clampOverlayRect(
  rect: OverlayRect,
  viewport: { width: number; height: number },
  minSize: number = MIN_OVERLAY_SIZE,
): OverlayRect {
  const { width: vw, height: vh } = viewport;

  let w = Math.max(minSize, Math.min(rect.width, vw, MAX_OVERLAY_SIZE));
  let h = Math.max(minSize, Math.min(rect.height, vh, MAX_OVERLAY_SIZE));

  let x = Math.max(0, Math.min(rect.x, vw - w));

  let y = Math.max(0, Math.min(rect.y, vh - h));

  return { x, y, width: w, height: h };
}

export const DEFAULT_OVERLAY_SIZE = 300;
export const DEFAULT_EDGE_MARGIN = 8;
export const DEFAULT_TOP_BAR_CLEARANCE = 56;

export interface OverlayLayoutMetrics {
  topInset?: number;
  rightInset?: number;
  topBarBottom?: number;
}

export function defaultOverlayRect(
  viewport: { width: number; height: number } = getViewport(),
  layout: OverlayLayoutMetrics = {},
): OverlayRect {
  const rightEdge = Math.max(DEFAULT_EDGE_MARGIN, layout.rightInset ?? 0);
  const topEdge = Math.max(DEFAULT_EDGE_MARGIN, layout.topInset ?? 0);
  const maxFitWidth = Math.max(MIN_OVERLAY_SIZE, viewport.width - rightEdge * 2);
  const size = Math.min(DEFAULT_OVERLAY_SIZE, maxFitWidth, viewport.height);
  const minY =
    layout.topBarBottom != null && layout.topBarBottom > 0
      ? Math.ceil(layout.topBarBottom) + DEFAULT_EDGE_MARGIN
      : topEdge + DEFAULT_TOP_BAR_CLEARANCE;
  return clampOverlayRect(
    {
      x: viewport.width - size - rightEdge,
      y: Math.max(topEdge, minY),
      width: size,
      height: size,
    },
    viewport,
  );
}

function readLayoutMetrics(): OverlayLayoutMetrics {
  const uiEl = document.getElementById("ui");
  const uiStyle = uiEl ? getComputedStyle(uiEl) : null;
  const topInset = uiStyle ? Number.parseFloat(uiStyle.paddingTop) || 0 : 0;
  const rightInset = uiStyle ? Number.parseFloat(uiStyle.paddingRight) || 0 : 0;
  const topActions = document.querySelector<HTMLElement>(".top-actions");
  const actionsRect = topActions?.getBoundingClientRect();
  const topBarBottom = actionsRect && actionsRect.height > 0 ? actionsRect.bottom : undefined;
  return { topInset, rightInset, topBarBottom };
}

function loadSavedOverlayRect(): OverlayRect | null {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (!saved) return null;
    const rect = JSON.parse(saved) as OverlayRect;
    if (
      rect &&
      typeof rect.x === "number" &&
      typeof rect.y === "number" &&
      typeof rect.width === "number" &&
      typeof rect.height === "number"
    ) {
      return rect;
    }
  } catch {
  }
  return null;
}

function saveOverlayRect(rect: OverlayRect): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(rect));
  } catch {
  }
}

type OverlayState = "closed" | "open" | "minimized";

let state: OverlayState = "closed";
let shownAtMs = 0;
let stepTimer: number | undefined;
let hideTimer: number | undefined;
let consumeGraceTimer: number | undefined;
let consumePollTimer: number | undefined;

let btnAdminQr: HTMLButtonElement | null = null;
let overlay: HTMLElement | null = null;
let qrImg: HTMLImageElement | null = null;
let statusEl: HTMLElement | null = null;
let minimizeBtn: HTMLButtonElement | null = null;
let resizeHandle: HTMLElement | null = null;
let pill: HTMLElement | null = null;

let hasSavedRect = false;
let currentRect: OverlayRect = {
  x: 0,
  y: DEFAULT_EDGE_MARGIN + DEFAULT_TOP_BAR_CLEARANCE,
  width: DEFAULT_OVERLAY_SIZE,
  height: DEFAULT_OVERLAY_SIZE,
};

let isDragging = false;
let isResizing = false;
let dragStart: { x: number; y: number; rect: OverlayRect; pointerId: number } | null = null;
let resizeStart: { x: number; y: number; rect: OverlayRect; pointerId: number } | null = null;

export function initGlobeAdminQr(
  options: {
    btnAdminQrSelector: string;
    overlaySelector: string;
    qrImgSelector: string;
    statusSelector: string;
    minimizeBtnSelector: string;
    resizeHandleSelector: string;
    pillSelector: string;
    cesiumContainerSelector: string;
  },
): void {
  btnAdminQr = document.querySelector<HTMLButtonElement>(options.btnAdminQrSelector);
  overlay = document.querySelector<HTMLElement>(options.overlaySelector);
  qrImg = document.querySelector<HTMLImageElement>(options.qrImgSelector);
  statusEl = document.querySelector<HTMLElement>(options.statusSelector);
  minimizeBtn = document.querySelector<HTMLButtonElement>(options.minimizeBtnSelector);
  resizeHandle = document.querySelector<HTMLElement>(options.resizeHandleSelector);
  pill = document.querySelector<HTMLElement>(options.pillSelector);

  if (!btnAdminQr || !overlay || !qrImg || !statusEl || !minimizeBtn || !resizeHandle || !pill) {
    console.error("globeAdminQr: missing required DOM elements");
    return;
  }

  const saved = loadSavedOverlayRect();
  hasSavedRect = saved !== null;
  currentRect = saved ?? defaultOverlayRect(getViewport(), readLayoutMetrics());

  updateOverlayStyle();

  btnAdminQr.addEventListener("click", () => {
    if (state === "closed") {
      openOverlay();
    } else if (state === "open") {
      closeOverlay();
    } else if (state === "minimized") {
      restoreOverlay();
    }
  });

  minimizeBtn.addEventListener("click", (e) => {
    e.stopPropagation();
    minimizeOverlay();
  });

  pill.addEventListener("click", () => {
    if (state === "minimized") {
      restoreOverlay();
    }
  });

  const header = overlay.querySelector<HTMLElement>(".admin-qr-header");
  if (header) {
    header.style.touchAction = "none";
    header.addEventListener("pointerdown", (e: PointerEvent) => {
      if (e.button !== 0 && e.button !== undefined) return;
      if ((e.target as Element).closest("button")) return;
      startDrag(e);
    });
  }

  resizeHandle.style.touchAction = "none";
  resizeHandle.addEventListener("pointerdown", (e: PointerEvent) => {
    if (e.button !== 0 && e.button !== undefined) return;
    startResize(e);
  });

  window.addEventListener("resize", () => {
    if (state !== "closed") {
      const viewport = getViewport();
      currentRect = hasSavedRect
        ? clampOverlayRect(currentRect, viewport)
        : defaultOverlayRect(viewport, readLayoutMetrics());
      updateOverlayStyle();
    }
  });

  window.addEventListener("pointermove", (e: PointerEvent) => {
    if (isDragging && dragStart) {
      doDrag(e);
    } else if (isResizing && resizeStart) {
      doResize(e);
    }
  });

  window.addEventListener("pointerup", () => {
    if (isDragging) {
      isDragging = false;
      if (overlay && dragStart) {
        try {
          overlay.releasePointerCapture?.(dragStart.pointerId);
        } catch {
        }
      }
      dragStart = null;
      hasSavedRect = true;
      saveOverlayRect(currentRect);
    }
    if (isResizing) {
      isResizing = false;
      if (resizeHandle && resizeStart) {
        try {
          resizeHandle.releasePointerCapture?.(resizeStart.pointerId);
        } catch {
        }
      }
      resizeStart = null;
      hasSavedRect = true;
      saveOverlayRect(currentRect);
    }
  });

  qrImg.addEventListener("error", async () => {
    if (!qrImg?.src) return;
    try {
      const res = await fetch(qrImg.src, { credentials: "same-origin" });
      if (res.status === 401 || res.status === 403) {
        showError(t("globe.adminQrError"));
        closeOverlay();
      }
    } catch {
    }
  });

  setState("closed");
}

function openOverlay(): void {
  if (state !== "closed") return;

  const viewport = getViewport();
  currentRect = hasSavedRect
    ? clampOverlayRect(currentRect, viewport)
    : defaultOverlayRect(viewport, readLayoutMetrics());

  setState("open");
  updateOverlayStyle();

  refreshQr();
  shownAtMs = Date.now();

  stepTimer = window.setInterval(() => refreshQr(), CHECKIN_STEP_SEC * 1000);
  hideTimer = window.setTimeout(() => closeOverlay(), ADMIN_PHONE_QR_TIMEOUT_MS);

  consumeGraceTimer = window.setTimeout(() => {
    void watchConsumed();
    consumePollTimer = window.setInterval(() => void watchConsumed(), 2000);
  }, CONSUME_POLL_GRACE_MS);

  if (statusEl) {
    statusEl.textContent = t("globe.adminQrStatus");
  }
}

function closeOverlay(): void {
  if (state === "closed") return;

  window.clearInterval(stepTimer);
  window.clearTimeout(hideTimer);
  window.clearTimeout(consumeGraceTimer);
  window.clearInterval(consumePollTimer);

  stepTimer = undefined;
  hideTimer = undefined;
  consumeGraceTimer = undefined;
  consumePollTimer = undefined;

  if (qrImg) {
    qrImg.removeAttribute("src");
  }

  shownAtMs = 0;
  setState("closed");
}

function minimizeOverlay(): void {
  if (state !== "open") return;

  window.clearInterval(stepTimer);
  window.clearTimeout(hideTimer);
  window.clearTimeout(consumeGraceTimer);
  window.clearInterval(consumePollTimer);

  stepTimer = undefined;
  hideTimer = undefined;
  consumeGraceTimer = undefined;
  consumePollTimer = undefined;

  if (qrImg) {
    qrImg.removeAttribute("src");
  }

  setState("minimized");
}

function restoreOverlay(): void {
  if (state !== "minimized") return;

  setState("open");
  updateOverlayStyle();

  refreshQr();
  shownAtMs = Date.now();

  stepTimer = window.setInterval(() => refreshQr(), CHECKIN_STEP_SEC * 1000);
  hideTimer = window.setTimeout(() => closeOverlay(), ADMIN_PHONE_QR_TIMEOUT_MS);

  consumeGraceTimer = window.setTimeout(() => {
    void watchConsumed();
    consumePollTimer = window.setInterval(() => void watchConsumed(), 2000);
  }, CONSUME_POLL_GRACE_MS);

  if (statusEl) {
    statusEl.textContent = t("globe.adminQrStatus");
  }
}

function refreshQr(): void {
  if (state !== "open" || !qrImg) return;
  const url = `/api/admin/checkin-qr.svg?t=${Date.now()}`;
  qrImg.src = url;
}

async function watchConsumed(): Promise<void> {
  if (state !== "open" || shownAtMs <= 0) return;
  if (Date.now() - shownAtMs < CONSUME_POLL_GRACE_MS) return;

  try {
    const res = await fetch(
      `/api/admin/checkin-qr/consumed?sinceMs=${encodeURIComponent(String(shownAtMs))}`,
      { credentials: "same-origin" },
    );
    if (!res.ok) return;
    const data = (await res.json()) as { consumed?: boolean };
    if (data.consumed) {
      closeOverlay();
      window.setTimeout(() => {
        if (state === "closed") {
          openOverlay();
        }
      }, 100);
    }
  } catch {
  }
}

function showError(message: string): void {
  if (statusEl) {
    statusEl.textContent = message;
  }
}

function updateOverlayStyle(): void {
  if (!overlay) return;

  overlay.style.left = `${currentRect.x}px`;
  overlay.style.top = `${currentRect.y}px`;
  overlay.style.width = `${currentRect.width}px`;
  overlay.style.height = `${currentRect.height}px`;
}

function getViewport(): { width: number; height: number } {
  return {
    width: window.innerWidth,
    height: window.innerHeight,
  };
}

function setState(newState: OverlayState): void {
  state = newState;

  if (!btnAdminQr || !overlay || !pill) return;

  btnAdminQr.setAttribute("aria-pressed", String(state === "open"));

  switch (state) {
    case "closed":
      overlay.hidden = true;
      pill.hidden = true;
      btnAdminQr.setAttribute("aria-expanded", "false");
      break;
    case "open":
      overlay.hidden = false;
      pill.hidden = true;
      btnAdminQr.setAttribute("aria-expanded", "true");
      break;
    case "minimized":
      overlay.hidden = true;
      pill.hidden = false;
      btnAdminQr.setAttribute("aria-expanded", "false");
      break;
  }
}

function startDrag(e: PointerEvent): void {
  if (!overlay || isResizing) return;

  isDragging = true;
  dragStart = {
    x: e.clientX,
    y: e.clientY,
    rect: { ...currentRect },
    pointerId: e.pointerId,
  };

  try {
    overlay.setPointerCapture(e.pointerId);
  } catch {
  }
  e.preventDefault();
}

function doDrag(e: PointerEvent): void {
  if (!dragStart || !overlay) return;

  const dx = e.clientX - dragStart.x;
  const dy = e.clientY - dragStart.y;

  const viewport = getViewport();
  currentRect = {
    ...dragStart.rect,
    x: dragStart.rect.x + dx,
    y: dragStart.rect.y + dy,
  };

  currentRect = clampOverlayRect(currentRect, viewport);
  updateOverlayStyle();
  e.preventDefault();
}

function startResize(e: PointerEvent): void {
  if (!resizeHandle || isDragging) return;

  isResizing = true;
  resizeStart = {
    x: e.clientX,
    y: e.clientY,
    rect: { ...currentRect },
    pointerId: e.pointerId,
  };

  try {
    resizeHandle.setPointerCapture(e.pointerId);
  } catch {
  }
  e.preventDefault();
}

function doResize(e: PointerEvent): void {
  if (!resizeStart || !overlay) return;

  const dx = e.clientX - resizeStart.x;
  const dy = e.clientY - resizeStart.y;

  const viewport = getViewport();

  let newWidth = resizeStart.rect.width + dx;
  let newHeight = resizeStart.rect.height + dy;

  const size = Math.max(newWidth, newHeight);
  newWidth = size;
  newHeight = size;

  currentRect = {
    ...resizeStart.rect,
    width: newWidth,
    height: newHeight,
  };

  currentRect = clampOverlayRect(currentRect, viewport);
  updateOverlayStyle();
  e.preventDefault();
}

export function showAdminQrOverlay(): void {
  if (state === "closed") {
    openOverlay();
  }
}

export function hideAdminQrOverlay(): void {
  closeOverlay();
}

export function isAdminQrOverlayVisible(): boolean {
  return state === "open";
}

export function isAdminQrOverlayMinimized(): boolean {
  return state === "minimized";
}
