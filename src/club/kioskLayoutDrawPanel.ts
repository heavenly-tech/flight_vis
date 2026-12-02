import {
  clampKioskDrawDistanceKm,
  KIOSK_DRAW_DISTANCE_KM_MAX,
  KIOSK_DRAW_DISTANCE_KM_MIN,
  KIOSK_DRAW_DISTANCE_KM_STEP,
} from "./kioskDrawDistance";
import { notifyKioskRefetch } from "./kioskSync";
import { t } from "../i18n/index";
import type { KioskQrLayout } from "./kioskQrLayout";

export type KioskLayoutDrawPanelOptions = {
  anchorToolbar: HTMLElement;
  getLayout: () => KioskQrLayout;
  setLayout: (layout: KioskQrLayout) => void;
  onDrawDistanceKmChange: (km: number) => void;
  getAspect: () => number;
  canEdit: () => boolean;
};

export type KioskLayoutDrawPanel = {
  syncChrome: () => void;
  syncLocale: () => void;
  destroy: () => void;
};

async function persistDrawDistance(layout: KioskQrLayout, aspect: number, km: number): Promise<KioskQrLayout> {
  const res = await fetch("/api/admin/kiosk-layout", {
    method: "PATCH",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      x: layout.x,
      y: layout.y,
      size: layout.size,
      aspect,
      draw_distance_km: km,
    }),
  });
  if (!res.ok) throw new Error(`save failed: ${res.status}`);
  return (await res.json()) as KioskQrLayout;
}

export function createKioskLayoutDrawPanel(opts: KioskLayoutDrawPanelOptions): KioskLayoutDrawPanel {
  const panel = document.createElement("section");
  panel.id = "kiosk-edit-visualization-panel";
  panel.className = "kiosk-edit-visualization-panel";
  panel.hidden = true;
  panel.setAttribute("role", "region");
  panel.setAttribute("aria-label", t("kiosk.editVisualizationPanelAria"));

  const panelTitle = document.createElement("h2");
  panelTitle.id = "kiosk-edit-visualization-panel-title";
  panelTitle.className = "kiosk-edit-visualization-panel-title";
  panelTitle.textContent = t("kiosk.editVisualizationPanelTitle");

  const controls = document.createElement("div");
  controls.className = "kiosk-draw-distance-controls";
  controls.setAttribute("aria-labelledby", panelTitle.id);

  const label = document.createElement("label");
  label.htmlFor = "kiosk-draw-distance-range";
  label.className = "kiosk-draw-distance-label";
  label.textContent = t("kiosk.drawDistance");

  const valueOut = document.createElement("output");
  valueOut.id = "kiosk-draw-distance-value";
  valueOut.className = "kiosk-draw-distance-value";
  valueOut.setAttribute("for", "kiosk-draw-distance-range");

  const range = document.createElement("input");
  range.type = "range";
  range.id = "kiosk-draw-distance-range";
  range.min = String(KIOSK_DRAW_DISTANCE_KM_MIN);
  range.max = String(KIOSK_DRAW_DISTANCE_KM_MAX);
  range.step = String(KIOSK_DRAW_DISTANCE_KM_STEP);
  range.setAttribute("aria-valuemin", range.min);
  range.setAttribute("aria-valuemax", range.max);

  const help = document.createElement("p");
  help.className = "kiosk-draw-distance-help";
  help.textContent = t("kiosk.drawDistanceHelp");

  controls.append(label, valueOut, range, help);
  panel.append(panelTitle, controls);
  opts.anchorToolbar.insertAdjacentElement("afterend", panel);

  const syncValueLabel = (km: number) => {
    valueOut.textContent = t("kiosk.drawDistanceKm", { km: String(km) });
    range.value = String(km);
    range.setAttribute("aria-valuenow", String(km));
  };

  let saveTimer: number | undefined;

  range.addEventListener("input", () => {
    const km = clampKioskDrawDistanceKm(Number(range.value));
    syncValueLabel(km);
    opts.onDrawDistanceKmChange(km);
    const next = { ...opts.getLayout(), drawDistanceKm: km };
    opts.setLayout(next);
    window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(() => {
      void (async () => {
        try {
          const layout = opts.getLayout();
          const updated = await persistDrawDistance(layout, opts.getAspect(), km);
          opts.setLayout(updated);
          notifyKioskRefetch();
        } catch (e) {
          console.error("[kioskLayoutDrawPanel] save failed:", e);
        }
      })();
    }, 350);
  });

  const syncChrome = () => {
    const show = opts.canEdit();
    panel.hidden = !show;
    if (show) {
      const km = clampKioskDrawDistanceKm(opts.getLayout().drawDistanceKm);
      syncValueLabel(km);
    }
  };

  const syncLocale = () => {
    panelTitle.textContent = t("kiosk.editVisualizationPanelTitle");
    panel.setAttribute("aria-label", t("kiosk.editVisualizationPanelAria"));
    label.textContent = t("kiosk.drawDistance");
    help.textContent = t("kiosk.drawDistanceHelp");
    if (!panel.hidden) {
      syncValueLabel(clampKioskDrawDistanceKm(Number(range.value)));
    }
  };

  syncChrome();

  return {
    syncChrome,
    syncLocale,
    destroy: () => {
      window.clearTimeout(saveTimer);
      panel.remove();
    },
  };
}