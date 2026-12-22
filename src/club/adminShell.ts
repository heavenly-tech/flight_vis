import { applyI18nDocument, t } from "../i18n/index";
import { loadAppShellState, mountAppShell } from "../design/appShell";
import {
  bindAdminSpaNavigation,
  isClubAdminRedirect,
  mountAdminNav,
  normalizeAdminPathname,
  requireAdmin,
} from "./adminCommon";
import { mountAdminClubTabs } from "./adminClubTabs";
import { ensureClubAdminOrRedirect } from "./adminGate";
import { adminRouteFromPath, type AdminRoute, type AdminRouteId } from "./adminRoutes";
import { adminViewHtml } from "./adminViewHtml";
import { startClubPage } from "./i18nPage";

export type AdminRouteDispose = () => void;

let booted = false;
let activeRouteId: AdminRouteId | null = null;
let activeDispose: AdminRouteDispose | null = null;
let navGeneration = 0;

function ensureChrome(): void {
  const main = document.querySelector<HTMLElement>("#main-content");
  if (!main || !main.parentElement) return;

  const ensureBeforeMain = (id: string, className: string): HTMLElement => {
    let el = document.getElementById(id);
    if (!el) {
      el = document.createElement("div");
      el.id = id;
      if (className) el.className = className;
    }
    if (main.contains(el) || el.nextElementSibling !== main) {
      main.parentElement!.insertBefore(el, main);
    }
    return el;
  };

  ensureBeforeMain("lang-slot", "lang-bar");
  ensureBeforeMain("admin-nav", "");
  const tabs = ensureBeforeMain("admin-club-tabs", "");
  const kiosk = ensureBeforeMain("open-kiosk-slot", "kiosk-link-bar");
  if (!adminRouteFromPath(location.pathname)?.hub) {
    tabs.hidden = true;
    kiosk.hidden = true;
  }
}

function setHubChrome(hub: boolean): void {
  const tabs = document.getElementById("admin-club-tabs");
  const kiosk = document.getElementById("open-kiosk-slot");
  if (tabs) tabs.hidden = !hub;
  if (kiosk) {
    kiosk.hidden = !hub;
    if (!hub) kiosk.replaceChildren();
  }
}

function replaceDialogs(html: string): void {
  for (const el of document.querySelectorAll("[data-admin-dialog]")) {
    el.remove();
  }
  if (!html.trim()) return;
  const wrap = document.createElement("div");
  wrap.innerHTML = html;
  for (const child of [...wrap.children]) {
    child.setAttribute("data-admin-dialog", "");
    document.body.appendChild(child);
  }
}

function paintView(route: AdminRoute): void {
  const view = adminViewHtml(route.id);
  const main = document.querySelector<HTMLElement>("#main-content");
  if (!main) return;
  main.className = "admin-shell fv-shell__main";
  if (view.dataPage) main.setAttribute("data-page", view.dataPage);
  else main.removeAttribute("data-page");
  main.innerHTML = view.mainHtml;
  replaceDialogs(view.dialogsHtml);
  const titleEl = document.querySelector("title");
  if (titleEl) {
    titleEl.setAttribute("data-i18n", view.titleKey);
    titleEl.textContent = t(view.titleKey);
  }
  applyI18nDocument(document);
}

async function activateRoute(route: AdminRoute): Promise<AdminRouteDispose | null> {
  switch (route.id) {
    case "types": {
      const { mountAdminTypes } = await import("./adminTypes");
      const controller = mountAdminTypes();
      try {
        const who = document.querySelector<HTMLParagraphElement>("#who");
        const admin = await requireAdmin();
        if (who) who.textContent = t("admin.types.signedInAs", { name: admin.name });
        await controller.refresh();
      } catch (e) {
        if (!isClubAdminRedirect(e)) {
          const list = document.querySelector<HTMLUListElement>("#list");
          if (list) {
            const li = document.createElement("li");
            li.textContent = t("admin.adminRequired");
            list.replaceChildren(li);
          }
        }
      }
      return null;
    }
    case "tails": {
      const { mountAdminTails } = await import("./adminTails");
      const controller = mountAdminTails();
      try {
        await requireAdmin();
        await controller.refresh();
      } catch (e) {
        if (!isClubAdminRedirect(e)) {
          const list = document.querySelector<HTMLUListElement>("#list");
          if (list) {
            const li = document.createElement("li");
            li.textContent = t("admin.adminRequired");
            list.replaceChildren(li);
          }
        }
      }
      return null;
    }
    case "pilots": {
      const { mountAdminPilots } = await import("./adminPilots");
      const controller = mountAdminPilots();
      try {
        await requireAdmin();
        await controller.refresh();
      } catch (e) {
        if (!isClubAdminRedirect(e)) {
          const memberships = document.querySelector<HTMLDivElement>("#memberships");
          if (memberships) {
            const p = document.createElement("p");
            p.textContent = t("api.adminOnly");
            memberships.replaceChildren(p);
          }
        }
      }
      return null;
    }
    case "requests": {
      const { mountAdminRequests } = await import("./adminRequests");
      const controller = mountAdminRequests();
      try {
        await requireAdmin();
        await controller.refresh();
      } catch (e) {
        if (!isClubAdminRedirect(e)) {
          const list = document.querySelector<HTMLDivElement>("#list");
          if (list) list.textContent = t("admin.adminRequired");
        }
      }
      return null;
    }
    case "checkouts": {
      const { mountAdminCheckouts } = await import("./adminCheckouts");
      const controller = mountAdminCheckouts();
      try {
        await requireAdmin();
        await controller.refresh();
      } catch (e) {
        if (!isClubAdminRedirect(e)) {
          const list = document.querySelector<HTMLUListElement>("#list");
          if (list) {
            const li = document.createElement("li");
            li.textContent = t("admin.adminRequired");
            list.replaceChildren(li);
          }
        }
      }
      return null;
    }
    case "map": {
      const { mountAdminMapPage } = await import("./adminMap");
      const mounted = mountAdminMapPage();
      await mounted.ready;
      return mounted.dispose;
    }
    case "settings": {
      const { activateAdminClubSettings } = await import("./adminClubSettings");
      await activateAdminClubSettings();
      return null;
    }
    case "kiosk": {
      const { activateAdminKiosk } = await import("./adminKiosk");
      await activateAdminKiosk();
      return null;
    }
    default:
      return null;
  }
}

export async function showAdminRoute(
  pathWithSearch: string,
  opts?: { push?: boolean; replace?: boolean },
): Promise<void> {
  const url = new URL(pathWithSearch, location.origin);
  const path = normalizeAdminPathname(url.pathname);
  if (path === "/club-admin-kiosk-layout.html") {
    location.assign(
      url.search
        ? `/club-screen.html?layoutEdit=1&${url.searchParams.toString()}`
        : "/club-screen.html?layoutEdit=1",
    );
    return;
  }
  const route = adminRouteFromPath(path);
  if (!route) {
    location.assign(pathWithSearch);
    return;
  }

  const nextUrl = `${route.path}${url.search}${url.hash}`;
  if (opts?.push) history.pushState({ adminSpa: true }, "", nextUrl);
  else if (opts?.replace) history.replaceState({ adminSpa: true }, "", nextUrl);

  if (activeDispose) {
    activeDispose();
    activeDispose = null;
  }

  const gen = ++navGeneration;
  setHubChrome(route.hub);
  if (activeRouteId !== route.id || opts?.push || opts?.replace) {
    paintView(route);
  }
  if (route.hub) mountAdminClubTabs();
  mountAdminNav();

  activeRouteId = route.id;
  const dispose = await activateRoute(route);
  if (gen !== navGeneration) {
    dispose?.();
    return;
  }
  activeDispose = dispose;
}

export async function bootAdminShell(): Promise<void> {
  if (booted) return;
  booted = true;
  document.documentElement.dataset.adminSpa = "1";
  document.body.classList.add("admin-page", "fv-page");
  ensureChrome();

  const [ok, , shell] = await Promise.all([
    ensureClubAdminOrRedirect(),
    startClubPage({ switcher: "#lang-slot" }),
    loadAppShellState(),
  ]);
  if (!ok) return;
  if (shell) mountAppShell(shell);

  bindAdminSpaNavigation((next) => {
    void showAdminRoute(next, { push: true });
  });
  window.addEventListener("popstate", () => {
    void showAdminRoute(`${location.pathname}${location.search}${location.hash}`);
  });

  mountAdminNav();
  const initialPath = normalizeAdminPathname(location.pathname);
  const initial = adminRouteFromPath(initialPath);
  if (!initial) return;
  setHubChrome(initial.hub);
  if (initial.hub) mountAdminClubTabs();
  ensureChrome();
  const needsPaint =
    initialPath === "/club-admin-checkin-qr.html" ||
    !document.querySelector("#main-content")?.querySelector("h1, form, section, #admin-map, #kiosk-phone-qr-section");
  if (needsPaint) {
    paintView(initial);
  } else {
    for (const el of document.querySelectorAll("dialog")) {
      el.setAttribute("data-admin-dialog", "");
    }
  }
  activeRouteId = initial.id;
  activeDispose = await activateRoute(initial);
}

export function resetAdminShellForTests(): void {
  booted = false;
  activeRouteId = null;
  activeDispose?.();
  activeDispose = null;
  navGeneration = 0;
}

if (typeof document !== "undefined" && document.querySelector("#admin-nav, #main-content")) {
  const path = normalizeAdminPathname(location.pathname);
  if (path.startsWith("/club-admin-") && path.endsWith(".html") && path !== "/club-admin-kiosk-layout.html") {
    void bootAdminShell();
  }
}
