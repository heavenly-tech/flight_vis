import { isClubAdminRedirect, mountAdminNav, requireAdmin } from "./adminCommon";
import { ADMIN_PHONE_QR_TIMEOUT_MS } from "./adminPhoneQr";
import { CHECKIN_STEP_SEC } from "./checkinStep";
import { startClubPage } from "./i18nPage";
import { mountOpenKioskLink } from "./openKioskLink";
import { t } from "../i18n/index";

export type AdminCheckinQrPhoneMount = {
  enable: () => void;
};

declare global {
  interface Window {
    __fvClubCheckinQrBoot?: string;
  }
}

const CONSUME_POLL_GRACE_MS = 8_000;

type HideReason = "manual" | "timeout" | "consumed";

export function mountAdminCheckinQrPhonePanel(): AdminCheckinQrPhoneMount | null {
  const qrPanel = document.querySelector<HTMLDivElement>("#qr-panel");
  const qrImg = document.querySelector<HTMLImageElement>("#qr-img");
  const btnShow = document.querySelector<HTMLButtonElement>("#btn-show-qr");
  const btnHide = document.querySelector<HTMLButtonElement>("#btn-hide-qr");
  const status = document.querySelector<HTMLParagraphElement>("#status");
  if (!qrPanel || !qrImg || !btnShow || !btnHide || !status) return null;
  const panel = qrPanel;
  const img = qrImg;
  const showBtn = btnShow;
  const hideBtn = btnHide;
  const statusEl = status;

  let visible = false;
  let shownAtMs = 0;
  let hideTimer: number | undefined;
  let stepTimer: number | undefined;
  let consumeGraceTimer: number | undefined;
  let consumePollTimer: number | undefined;

  function setVisible(next: boolean, reason: HideReason = "manual"): void {
    visible = next;
    panel.hidden = !visible;
    showBtn.hidden = visible;
    hideBtn.hidden = !visible;
    if (!visible) {
      window.clearTimeout(hideTimer);
      window.clearInterval(stepTimer);
      window.clearTimeout(consumeGraceTimer);
      window.clearInterval(consumePollTimer);
    img.removeAttribute("src");
    if (reason === "consumed") {
      statusEl.textContent = t("admin.checkinQrAlreadyUsed");
    } else if (reason === "timeout") {
      statusEl.textContent = t("admin.checkinQrHidden");
    } else {
      statusEl.textContent = "";
    }
      return;
    }
    shownAtMs = Date.now();
    refreshQr();
    statusEl.textContent = t("admin.checkinQrRotateHint", { seconds: String(CHECKIN_STEP_SEC) });
    stepTimer = window.setInterval(() => refreshQr(), CHECKIN_STEP_SEC * 1000);
    hideTimer = window.setTimeout(() => setVisible(false, "timeout"), ADMIN_PHONE_QR_TIMEOUT_MS);
    consumeGraceTimer = window.setTimeout(() => {
      void watchConsumed();
      consumePollTimer = window.setInterval(() => void watchConsumed(), 2000);
    }, CONSUME_POLL_GRACE_MS);
  }

  function refreshQr(): void {
    if (!visible) return;
    const url = `/api/admin/checkin-qr.svg?t=${Date.now()}`;
    img.src = url;
  }

  async function watchConsumed(): Promise<void> {
    if (!visible || shownAtMs <= 0) return;
    if (Date.now() - shownAtMs < CONSUME_POLL_GRACE_MS) return;
    try {
      const res = await fetch(
        `/api/admin/checkin-qr/consumed?sinceMs=${encodeURIComponent(String(shownAtMs))}`,
        { credentials: "same-origin" },
      );
      if (!res.ok) return;
      const data = (await res.json()) as { consumed?: boolean };
      if (data.consumed) {
        setVisible(false, "consumed");
      }
    } catch {
      /* ignore */
    }
  }

  showBtn.addEventListener("click", () => setVisible(true));
  hideBtn.addEventListener("click", () => setVisible(false, "manual"));
  showBtn.disabled = true;

  return {
    enable: () => {
      showBtn.removeAttribute("disabled");
      showBtn.disabled = false;
    },
  };
}

const openKioskSlot = document.querySelector<HTMLDivElement>("#open-kiosk-slot");

if (
  typeof document !== "undefined" &&
  document.documentElement.dataset.adminSpa !== "1" &&
  document.querySelector("#kiosk-phone-qr-section") === null &&
  document.querySelector("#btn-show-qr")
) {
  window.__fvClubCheckinQrBoot = "script";
  const panel = mountAdminCheckinQrPhonePanel();

  void (async () => {
    try {
      void startClubPage({ switcher: "#lang-slot" });
      mountAdminNav();
      window.__fvClubCheckinQrBoot = "gate";
      await requireAdmin();
      await mountOpenKioskLink(openKioskSlot);
      panel?.enable();
      document.body.dataset.checkinQrReady = "1";
      window.__fvClubCheckinQrBoot = "ready";
    } catch (e) {
      window.__fvClubCheckinQrBoot = isClubAdminRedirect(e) ? "redirect" : "error";
      if (!isClubAdminRedirect(e)) {
        const statusEl = document.querySelector<HTMLParagraphElement>("#status");
        if (statusEl) statusEl.textContent = t("admin.adminRequired");
      }
    }
  })();
}