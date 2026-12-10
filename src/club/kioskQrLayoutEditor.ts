import {
  applyLayoutToEl,
  clampKioskQrLayout,
  type KioskQrLayout,
} from "./kioskQrLayout";
import { notifyKioskRefetch } from "./kioskSync";
import { t } from "../i18n/index";

const RESIZE_HANDLE_CLASS = "kiosk-qr-resize-handle";

export type KioskQrLayoutEditorOptions = {
  qrWrap: HTMLElement;
  qrImg: HTMLElement;
  viewport: HTMLElement;
  getLayout: () => KioskQrLayout;
  setLayout: (layout: KioskQrLayout) => void;
  paintQr: () => void;
  getAspect: () => number;
  canEdit: () => boolean;
  isUnattendedKiosk: () => boolean;
  onSaveError?: (message: string) => void;
};

export type KioskQrLayoutEditor = {
  setEditMode: (on: boolean) => void;
  isEditMode: () => boolean;
  syncChrome: () => void;
  destroy: () => void;
};

async function persistLayout(layout: KioskQrLayout, aspect: number): Promise<KioskQrLayout> {
  const res = await fetch("/api/admin/kiosk-layout", {
    method: "PATCH",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ x: layout.x, y: layout.y, size: layout.size, aspect }),
  });
  if (!res.ok) throw new Error(`save failed: ${res.status}`);
  return (await res.json()) as KioskQrLayout;
}

function pointerLayoutFromRect(
  left: number,
  top: number,
  side: number,
  viewport: HTMLElement,
  aspect: number,
  layout: KioskQrLayout,
): KioskQrLayout {
  const rect = viewport.getBoundingClientRect();
  const short = Math.min(rect.width, rect.height);
  const size = side / short;
  const x = (left - rect.left) / rect.width;
  const y = (top - rect.top) / rect.height;
  return {
    ...clampKioskQrLayout(x, y, size, aspect),
    checkinQrVisible: layout.checkinQrVisible,
    rev: layout.rev,
  };
}

export function createKioskQrLayoutEditor(opts: KioskQrLayoutEditorOptions): KioskQrLayoutEditor {
  const { qrWrap, qrImg, viewport } = opts;
  let editMode = false;
  let saveTimer: number | undefined;
  let mode: "move" | "resize" | null = null;
  let startX = 0;
  let startY = 0;
  let startLayout: KioskQrLayout = opts.getLayout();
  let startSide = 0;

  let resizeHandle = qrWrap.querySelector<HTMLElement>(`.${RESIZE_HANDLE_CLASS}`);
  if (!resizeHandle) {
    resizeHandle = document.createElement("span");
    resizeHandle.className = RESIZE_HANDLE_CLASS;
    resizeHandle.setAttribute("aria-hidden", "true");
    resizeHandle.hidden = true;
    qrWrap.appendChild(resizeHandle);
  }

  const scheduleSave = () => {
    window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(() => {
      void (async () => {
        try {
          const layout = opts.getLayout();
          const updated = await persistLayout(layout, opts.getAspect());
          opts.setLayout(updated);
          opts.paintQr();
          notifyKioskRefetch();
        } catch (e) {
          console.error("[kioskQrLayoutEditor] save failed:", e);
          opts.onSaveError?.(t("kiosk.layoutSaveFailed"));
        }
      })();
    }, 400);
  };

  const onPointerDown = (ev: PointerEvent) => {
    if (!editMode || !opts.canEdit()) return;
    ev.stopPropagation();
    if (typeof ev.stopImmediatePropagation === "function") ev.stopImmediatePropagation();
    if (ev.target === resizeHandle) {
      mode = "resize";
      startSide = qrWrap.offsetWidth;
    } else {
      mode = "move";
    }
    startLayout = { ...opts.getLayout() };
    startX = ev.clientX;
    startY = ev.clientY;
    const captureTarget = ev.target === resizeHandle ? resizeHandle! : qrWrap;
    captureTarget.setPointerCapture(ev.pointerId);
    ev.preventDefault();
  };

  const onPointerMove = (ev: PointerEvent) => {
    if (!mode || !editMode) return;
    const dx = ev.clientX - startX;
    const dy = ev.clientY - startY;
    const rect = viewport.getBoundingClientRect();
    const short = Math.min(rect.width, rect.height);
    const aspect = opts.getAspect();
    let next: KioskQrLayout;
    if (mode === "move") {
      const left = rect.left + startLayout.x * rect.width + dx;
      const top = rect.top + startLayout.y * rect.height + dy;
      const side = startLayout.size * short;
      next = pointerLayoutFromRect(left, top, side, viewport, aspect, startLayout);
    } else {
      const side = Math.max(short * 0.18, startSide + Math.max(dx, dy));
      const left = rect.left + startLayout.x * rect.width;
      const top = rect.top + startLayout.y * rect.height;
      next = pointerLayoutFromRect(left, top, side, viewport, aspect, startLayout);
    }
    opts.setLayout(next);
    applyLayoutToEl(qrWrap, next, viewport);
  };

  const onPointerUp = () => {
    if (!mode) return;
    mode = null;
    scheduleSave();
  };

  qrWrap.addEventListener("pointerdown", onPointerDown);
  resizeHandle.addEventListener("pointerdown", onPointerDown);
  window.addEventListener("pointermove", onPointerMove);
  window.addEventListener("pointerup", onPointerUp);

  const nudgeLayout = (dxFrac: number, dyFrac: number, dSize: number): void => {
    if (!editMode || !opts.canEdit()) return;
    const layout = opts.getLayout();
    const aspect = opts.getAspect();
    const rect = viewport.getBoundingClientRect();
    const short = Math.min(rect.width, rect.height);
    const left = rect.left + (layout.x + dxFrac) * rect.width;
    const top = rect.top + (layout.y + dyFrac) * rect.height;
    const side = Math.max(short * 0.18, layout.size * short + dSize * short);
    const next = pointerLayoutFromRect(left, top, side, viewport, aspect, layout);
    opts.setLayout(next);
    applyLayoutToEl(qrWrap, next, viewport);
    scheduleSave();
  };

  const onKeyDown = (ev: KeyboardEvent) => {
    if (!editMode || !opts.canEdit() || opts.isUnattendedKiosk()) return;
    const step = ev.shiftKey ? 0.03 : 0.012;
    if (ev.key === "ArrowLeft") {
      ev.preventDefault();
      nudgeLayout(-step, 0, 0);
    } else if (ev.key === "ArrowRight") {
      ev.preventDefault();
      nudgeLayout(step, 0, 0);
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      nudgeLayout(0, -step, 0);
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      nudgeLayout(0, step, 0);
    } else if (ev.key === "+" || ev.key === "=") {
      ev.preventDefault();
      nudgeLayout(0, 0, 0.02);
    } else if (ev.key === "-" || ev.key === "_") {
      ev.preventDefault();
      nudgeLayout(0, 0, -0.02);
    }
  };

  qrWrap.addEventListener("keydown", onKeyDown);

  const syncChrome = () => {
    const editing = editMode && opts.canEdit() && !opts.isUnattendedKiosk();
    qrWrap.classList.toggle("is-visualization-editing", editing);
    qrWrap.dataset.visualizationEditing = editing ? "true" : "false";
    if (resizeHandle) resizeHandle.hidden = !editing;
    qrWrap.style.pointerEvents = editing ? "auto" : "none";
    qrImg.style.pointerEvents = editing ? "none" : "auto";
    if (editing) {
      qrWrap.tabIndex = 0;
      qrWrap.setAttribute("role", "application");
      qrWrap.setAttribute("aria-label", t("kiosk.editVisualizationQrAria"));
    } else {
      qrWrap.removeAttribute("tabindex");
      qrWrap.removeAttribute("role");
      qrWrap.removeAttribute("aria-label");
    }
  };

  const setEditMode = (on: boolean) => {
    editMode = on;
    syncChrome();
    if (editMode && opts.canEdit() && !opts.isUnattendedKiosk()) {
      qrWrap.focus({ preventScroll: true });
    }
  };

  const destroy = () => {
    window.clearTimeout(saveTimer);
    qrWrap.removeEventListener("pointerdown", onPointerDown);
    resizeHandle?.removeEventListener("pointerdown", onPointerDown);
    window.removeEventListener("pointermove", onPointerMove);
    window.removeEventListener("pointerup", onPointerUp);
    qrWrap.removeEventListener("keydown", onKeyDown);
  };

  syncChrome();

  return {
    setEditMode,
    isEditMode: () => editMode,
    syncChrome,
    destroy,
  };
}

export function createEditLayoutToggleButton(
  toolbar: HTMLElement,
  onToggle: (next: boolean) => void,
): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.id = "btn-edit-visualization";
  btn.className = "btn-secondary kiosk-edit-visualization-btn";
  btn.setAttribute("aria-pressed", "false");
  btn.setAttribute("aria-label", t("kiosk.editVisualizationToggleAria"));
  btn.title = t("kiosk.editVisualization");
  btn.textContent = t("kiosk.editVisualization");
  btn.addEventListener("click", () => {
    const next = btn.getAttribute("aria-pressed") !== "true";
    btn.setAttribute("aria-pressed", next ? "true" : "false");
    onToggle(next);
  });
  toolbar.appendChild(btn);
  return btn;
}