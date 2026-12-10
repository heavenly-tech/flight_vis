import "./adminMap.css";
import { ensureClubAdminOrRedirect } from "./adminGate";
import { mountAdminClubTabs } from "./adminClubTabs";
import { api, isClubAdminRedirect, mountAdminNav, requireAdmin } from "./adminCommon";
import { mountAdminCheckinQrPhonePanel } from "./adminCheckinQr";
import { startClubPage } from "./i18nPage";
import { notifyKioskRefetch } from "./kioskSync";
import { mountOpenKioskLink } from "./openKioskLink";
import { t } from "../i18n/index";

declare global {
  interface Window {
    __fvClubCheckinQrBoot?: string;
  }
}

function mountKioskCheckinVisibleControl(): void {
  const toggle = document.querySelector<HTMLInputElement>("#kiosk-checkin-visible-toggle");
  const saveBtn = document.querySelector<HTMLButtonElement>("#kiosk-checkin-visible-save");
  const msgEl = document.querySelector<HTMLParagraphElement>("#kiosk-checkin-visible-msg");
  if (!toggle || !saveBtn) return;

  let saving = false;

  saveBtn.addEventListener("click", async () => {
    if (saving) return;
    saving = true;
    saveBtn.disabled = true;
    if (msgEl) {
      msgEl.setAttribute("role", "status");
      msgEl.textContent = t("admin.saving");
    }
    try {
      const res = await fetch("/api/admin/club/kiosk-checkin-qr-visible", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ visible: toggle.checked }),
      });
      if (res.ok) {
        if (msgEl) msgEl.textContent = t("admin.saved");
        notifyKioskRefetch();
      } else if (msgEl) {
        msgEl.setAttribute("role", "alert");
        msgEl.textContent = t("api.dbError");
      }
    } catch {
      if (msgEl) {
        msgEl.setAttribute("role", "alert");
        msgEl.textContent = t("api.dbError");
      }
    } finally {
      saving = false;
      saveBtn.disabled = false;
    }
  });

  void (async () => {
    try {
      const layout = await api<{ checkinQrVisible?: boolean }>("/api/admin/kiosk-layout");
      if (typeof layout.checkinQrVisible === "boolean") {
        toggle.checked = layout.checkinQrVisible;
      }
    } catch {
      /* admin gate handles redirect */
    }
  })();
}

function bootAdminKiosk(): void {
  if (!document.querySelector("#kiosk-phone-qr-section")) return;

  const phonePanel = mountAdminCheckinQrPhonePanel();
  mountKioskCheckinVisibleControl();

  window.__fvClubCheckinQrBoot = "script";
  void (async () => {
    window.__fvClubCheckinQrBoot = "gate";
    if (!(await ensureClubAdminOrRedirect())) return;
    await startClubPage({ switcher: "#lang-slot" });
    mountAdminNav();
    mountAdminClubTabs();
    try {
      await requireAdmin();
      await mountOpenKioskLink(document.querySelector("#open-kiosk-slot"));
      phonePanel?.enable();
      document.body.dataset.checkinQrReady = "1";
      window.__fvClubCheckinQrBoot = "ready";
    } catch (e) {
      window.__fvClubCheckinQrBoot = isClubAdminRedirect(e) ? "redirect" : "error";
      if (!isClubAdminRedirect(e)) {
        const status = document.querySelector<HTMLParagraphElement>("#status");
        if (status) status.textContent = t("admin.adminRequired");
      }
    }
  })();
}

if (typeof document !== "undefined") {
  bootAdminKiosk();
}