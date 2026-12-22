import "./adminMap.css";
import { ensureClubAdminOrRedirect } from "./adminGate";
import { mountAdminClubTabs } from "./adminClubTabs";
import { api, isClubAdminRedirect, mountAdminNav, requireAdmin } from "./adminCommon";
import {
  DEFAULT_NEARBY_PUBLIC_RADIUS_KM,
  mountClubNearbyPublicSetting,
  mountClubTrailSetting,
  mountDeleteClubSection,
} from "./adminMap";
import { startClubPage } from "./i18nPage";
import { notifyKioskRefetch } from "./kioskSync";
import { mountOpenKioskLink } from "./openKioskLink";
import { parseTrailMinutes, DEFAULT_TRAIL_MINUTES } from "./liveTrail";
import { normalizeBaseAerodrome } from "./tileMapRenderer";
import { bundledLocaleIds, localeLabel, t } from "../i18n/index";

const clubLocaleSelect = document.querySelector<HTMLSelectElement>("#club-locale-select");
const clubLocaleHelp = document.querySelector<HTMLParagraphElement>("#club-locale-help");
const clubLocaleSave = document.querySelector<HTMLButtonElement>("#club-locale-save");
const clubLocaleMsg = document.querySelector<HTMLParagraphElement>("#club-locale-msg");
const clubSlugInput = document.querySelector<HTMLInputElement>("#club-slug-input");
const clubSlugHelp = document.querySelector<HTMLParagraphElement>("#club-slug-help");
const clubSlugSave = document.querySelector<HTMLButtonElement>("#club-slug-save");
const clubSlugMsg = document.querySelector<HTMLParagraphElement>("#club-slug-msg");
const clubBaseIcaoInput = document.querySelector<HTMLInputElement>("#club-base-icao-input");
const clubBaseLatInput = document.querySelector<HTMLInputElement>("#club-base-lat-input");
const clubBaseLonInput = document.querySelector<HTMLInputElement>("#club-base-lon-input");
const clubBaseSave = document.querySelector<HTMLButtonElement>("#club-base-save");
const clubBaseMsg = document.querySelector<HTMLParagraphElement>("#club-base-msg");
const openKioskSlot = document.querySelector<HTMLDivElement>("#open-kiosk-slot");

function bootAdminClubSettings(): void {
  if (!clubSlugInput) return;

  let currentClubSlug = "cas-tobalaba";
  const deleteClubCtrl = mountDeleteClubSection();
  const trailCtrl = mountClubTrailSetting(() => {
    notifyKioskRefetch();
  });
  const nearbyPublicCtrl = mountClubNearbyPublicSetting(() => {
    notifyKioskRefetch();
  });

  function paintSlugHelp(): void {
    const slug = currentClubSlug || "cas-tobalaba";
    if (clubLocaleHelp) {
      clubLocaleHelp.textContent = t("admin.clubDefaultLanguageHelp", { slug });
    }
    if (clubSlugHelp) {
      clubSlugHelp.textContent = t("admin.clubSlugHelp", { slug });
    }
  }

  function mountClubLocalePicker(current?: string): void {
    if (!clubLocaleSelect) return;
    clubLocaleSelect.replaceChildren(
      ...bundledLocaleIds().map((id) => {
        const opt = document.createElement("option");
        opt.value = id;
        opt.textContent = localeLabel(id);
        opt.selected = id === (current ?? "es");
        return opt;
      }),
    );
  }

  function slugApiMessage(res: Response, payload: { error?: string }): string {
    if (res.ok) return t("admin.clubSlugSaved");
    const err = payload.error ?? "";
    if (err === "invalid slug") return t("api.invalidSlug");
    if (err === "slug taken") return t("api.slugTaken");
    if (err === "unchanged") return t("api.unchanged");
    return t("api.dbError");
  }

  clubSlugSave?.addEventListener("click", async () => {
    if (!clubSlugInput) return;
    const slug = clubSlugInput.value.trim().toLowerCase();
    const res = await fetch("/api/admin/club/slug", {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ slug }),
    });
    const payload = (await res.json().catch(() => ({}))) as { error?: string; slug?: string };
    if (res.ok && payload.slug) {
      clubSlugInput.value = payload.slug;
      currentClubSlug = payload.slug;
      paintSlugHelp();
      deleteClubCtrl.updateSlug(payload.slug);
      notifyKioskRefetch();
    }
    if (clubSlugMsg) clubSlugMsg.textContent = slugApiMessage(res, payload);
  });

  clubLocaleSave?.addEventListener("click", async () => {
    if (!clubLocaleSelect) return;
    const res = await fetch("/api/admin/club/locale", {
      method: "PATCH",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ locale: clubLocaleSelect.value }),
    });
    if (clubLocaleMsg) {
      clubLocaleMsg.textContent = res.ok ? t("admin.clubDefaultLanguageSaved") : t("api.dbError");
    }
  });

  clubBaseSave?.addEventListener("click", async () => {
    if (!clubBaseIcaoInput || !clubBaseLatInput || !clubBaseLonInput) return;

    const icao = clubBaseIcaoInput.value.trim();
    const lat = parseFloat(clubBaseLatInput.value.trim());
    const lon = parseFloat(clubBaseLonInput.value.trim());

    const res = await fetch("/api/admin/club/base", {
      method: "PATCH",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ icao, lat, lon }),
    });

    if (res.ok) {
      const data = (await res.json()) as { icao: string | null; lat: number | null; lon: number | null };
      if (clubBaseMsg) {
        clubBaseMsg.textContent = t("admin.baseSaved");
      }
      if (data.icao) clubBaseIcaoInput.value = data.icao;
      if (data.lat !== null) clubBaseLatInput.value = String(data.lat);
      if (data.lon !== null) clubBaseLonInput.value = String(data.lon);
      notifyKioskRefetch();
    } else {
      const payload = (await res.json().catch(() => ({}))) as { error?: string };
      if (clubBaseMsg) {
        clubBaseMsg.textContent = payload.error ? t("admin.invalidBase") : t("api.dbError");
      }
    }
  });

  window.addEventListener("fv-locale-change", () => {
    paintSlugHelp();
    trailCtrl.relocalize();
    nearbyPublicCtrl.relocalize();
  });

  void (async () => {
    if (!(await ensureClubAdminOrRedirect())) return;
    await startClubPage({ switcher: "#lang-slot" });
    mountAdminNav();
    mountAdminClubTabs();
    try {
      const me = await api<{
        pilot?: { role?: string } | null;
        clubDefaultLocale?: string;
        clubTrailMinutesDefault?: number;
        clubShowNearbyPublic?: boolean;
        clubNearbyPublicRadiusKm?: number;
        clubSlug?: string;
      }>("/api/club/me");
      mountClubLocalePicker(me.clubDefaultLocale ?? "es");
      if (me.clubSlug) currentClubSlug = me.clubSlug;
      if (clubSlugInput) clubSlugInput.value = me.clubSlug ?? "";
      paintSlugHelp();
      const isAdmin = me.pilot?.role === "admin";
      deleteClubCtrl.configure({
        isAdmin,
        clubSlug: me.clubSlug ?? null,
      });
      trailCtrl.configure({
        isAdmin,
        trailMinutes: parseTrailMinutes(me.clubTrailMinutesDefault, DEFAULT_TRAIL_MINUTES),
      });
      nearbyPublicCtrl.configure({
        isAdmin,
        showNearbyPublic: me.clubShowNearbyPublic ?? true,
        nearbyPublicRadiusKm:
          typeof me.clubNearbyPublicRadiusKm === "number"
            ? me.clubNearbyPublicRadiusKm
            : DEFAULT_NEARBY_PUBLIC_RADIUS_KM,
      });
      await mountOpenKioskLink(openKioskSlot, { clubSlug: me.clubSlug ?? null });

      const baseRes = await api<{ icao: string | null; lat: number | null; lon: number | null }>(
        "/api/admin/club/base",
      );
      if (clubBaseIcaoInput) clubBaseIcaoInput.value = baseRes.icao ?? "";
      if (clubBaseLatInput) clubBaseLatInput.value = baseRes.lat !== null ? String(baseRes.lat) : "";
      if (clubBaseLonInput) clubBaseLonInput.value = baseRes.lon !== null ? String(baseRes.lon) : "";
      normalizeBaseAerodrome(baseRes);

      await requireAdmin();
    } catch (e) {
      if (!isClubAdminRedirect(e)) {
        const main = document.querySelector("main");
        if (main) {
          const p = document.createElement("p");
          p.className = "status-msg";
          p.setAttribute("role", "alert");
          p.textContent = t("admin.adminRequired");
          main.appendChild(p);
        }
      }
    }
  })();
}

if (
  typeof document !== "undefined" &&
  document.querySelector("#club-slug") &&
  !document.querySelector("#admin-map")
) {
  bootAdminClubSettings();
}