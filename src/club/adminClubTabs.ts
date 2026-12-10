import "./adminClubTabs.css";
import { isAdminNavLinkActive, normalizeAdminPathname } from "./adminCommon";
import { t } from "../i18n/index";

const CLUB_HUB_TAB_KEYS = [
  ["club-admin-map.html", "nav.adminClubMap"],
  ["club-admin-settings.html", "nav.adminClubSettings"],
  ["club-admin-kiosk.html", "nav.adminClubKiosk"],
] as const;

let clubTabsLocaleBound = false;

export function isClubHubAdminPath(pathname: string): boolean {
  const p = normalizeAdminPathname(pathname);
  return (
    p === "/club-admin-map.html" ||
    p === "/club-admin-settings.html" ||
    p === "/club-admin-kiosk.html" ||
    p === "/club-admin-checkin-qr.html"
  );
}

function mountAdminClubTabsInner(): void {
  const slot = document.querySelector("#admin-club-tabs");
  if (!slot) return;

  const nav = document.createElement("nav");
  nav.className = "admin-club-tabs";
  nav.setAttribute("aria-label", t("nav.adminClubHubAria"));

  const currentPath = typeof location !== "undefined" ? location.pathname : "/";
  for (const [href, key] of CLUB_HUB_TAB_KEYS) {
    const a = document.createElement("a");
    const target = `/${href}`;
    a.href = target;
    a.textContent = t(key);
    if (isAdminNavLinkActive(target, currentPath)) {
      a.setAttribute("aria-current", "page");
    }
    nav.appendChild(a);
  }
  slot.replaceChildren(nav);
}

export function mountAdminClubTabs(): void {
  if (!clubTabsLocaleBound) {
    clubTabsLocaleBound = true;
    window.addEventListener("fv-locale-change", () => mountAdminClubTabsInner());
    window.addEventListener("fv-i18n-ready", () => mountAdminClubTabsInner());
  }
  mountAdminClubTabsInner();
}