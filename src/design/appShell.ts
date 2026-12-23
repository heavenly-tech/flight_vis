import { performAccountLogout, pendingAccessRequestsCount } from "../club/adminCommon";
import {
  clearClubSessionCaches,
  getPendingCounts,
  peekCachedShell,
  writeCachedShell,
  type ShellCachePayload,
} from "../club/clubSession";
import type { AccountMembership } from "../entrar/misClubs";
import { ACCOUNT_HOME_PATH } from "../club/accountLanding";
import { getAuth, type AuthStatus } from "../api";
import { t } from "../i18n/index";
import {
  bindPointerMapHide,
  bindTopEdgeReveal,
  createChromeAutoHide,
  ensureChromeRestoreButton,
} from "./chromeAutoHide";

export type AppShellRole = "pilot" | "admin" | "noclub" | "pending";

export type AppShellState = {
  email: string;
  initials: string;
  role: AppShellRole;
  activeMembership: AccountMembership | null;
  memberships: AccountMembership[];
  auth: AuthStatus;
  pendingRequests: number;
};

export type AppShellContextAction = {
  id: string;
  label: string;
  href?: string;
  onClick?: () => void;
};

export type AppShellOptions = {
  hideUpload?: boolean;
  contextActions?: AppShellContextAction[];
  activePath?: string;
};

export type AppShellMount = {
  refresh: (partial?: Partial<AppShellState>) => void;
};

export const APP_SHELL_CHROME_HIDDEN = "app-shell-chrome-hidden";

function pathIsHome(path: string): boolean {
  return path.includes("home.html");
}

function pathIsFlights(path: string): boolean {
  return path.includes("club-pilot.html") || path.includes("club-flight.html");
}

function pathIsAdmin(path: string): boolean {
  return path.includes("club-admin-");
}

function pathIsScreen(path: string): boolean {
  return path.includes("club-screen.html");
}

function pathIsAccount(path: string): boolean {
  return path.includes("account.html") || path.includes("account-clubs.html");
}

function navClass(active: boolean): string {
  return active ? "is-active" : "";
}

function ariaCurrent(active: boolean): string {
  return active ? 'aria-current="page"' : "";
}

function initialsFromEmail(email: string): string {
  const local = email.split("@")[0] ?? "";
  const parts = local.split(/[._-]+/).filter(Boolean);
  if (parts.length >= 2) {
    return `${parts[0]![0] ?? ""}${parts[1]![0] ?? ""}`.toUpperCase();
  }
  return (local.slice(0, 2) || "FV").toUpperCase();
}

function staffRole(role: string | undefined): boolean {
  return role === "admin" || role === "staff";
}

function shellFromCache(cached: ShellCachePayload): AppShellState {
  const memberships = (cached.memberships ?? []) as AccountMembership[];
  const activeId = cached.activeMembershipId;
  const active =
    activeId != null ? memberships.find((m) => m.id === activeId) ?? null : null;
  return {
    email: cached.email,
    initials: cached.initials,
    role: cached.role,
    activeMembership: active,
    memberships,
    auth: cached.auth,
    pendingRequests: cached.pendingRequests,
  };
}

function toShellCache(state: AppShellState): ShellCachePayload {
  return {
    email: state.email,
    initials: state.initials,
    role: state.role,
    activeMembershipId: state.activeMembership?.id ?? null,
    memberships: state.memberships,
    pendingRequests: state.pendingRequests,
    auth: state.auth,
  };
}

export async function loadAppShellState(opts?: {
  force?: boolean;
}): Promise<AppShellState | null> {
  const cached = !opts?.force ? peekCachedShell() : null;
  if (cached) {
    void refreshAppShellStateInBackground();
    return shellFromCache(cached);
  }
  return fetchAppShellState();
}

async function fetchAppShellState(): Promise<AppShellState | null> {
  try {
    const meFetch = fetch("/api/account/me", { credentials: "same-origin" }).catch(
      () => null,
    );
    const authFetch = getAuth().catch(
      (): AuthStatus => ({
        authenticated: false,
        configured: true,
        canManageLibrary: false,
      }),
    );
    const [meRes, auth] = await Promise.all([meFetch, authFetch]);
    if (!meRes || !meRes.ok) return null;
    const me = (await meRes.json()) as {
      account?: { email?: string };
      activeMembershipId?: string | null;
      memberships?: AccountMembership[];
    };
    const memberships = me.memberships ?? [];
    const activeId = me.activeMembershipId ?? null;
    const active =
      activeId != null ? memberships.find((m) => m.id === activeId) ?? null : null;
    const email = typeof me.account?.email === "string" ? me.account.email.trim() : "";

    let role: AppShellRole = "noclub";
    if (active?.status === "pending") role = "pending";
    else if (active?.status === "active") role = staffRole(active.role) ? "admin" : "pilot";
    else if (memberships.some((m) => m.status === "active")) role = "pilot";
    else if (memberships.some((m) => m.status === "pending")) role = "pending";

    let pendingRequests = 0;
    if (role === "admin") {
      const counts = await getPendingCounts();
      if (counts) pendingRequests = pendingAccessRequestsCount(counts);
    }

    const state: AppShellState = {
      email,
      initials: initialsFromEmail(email || "fv"),
      role,
      activeMembership: active,
      memberships,
      auth,
      pendingRequests,
    };
    writeCachedShell(toShellCache(state));
    return state;
  } catch {
    return null;
  }
}

function refreshAppShellStateInBackground(): void {
  void fetchAppShellState();
}

function ensureShellSlots(): { header: HTMLElement; tabbar: HTMLElement } {
  let header = document.getElementById("app-shell-header");
  let tabbar = document.getElementById("app-shell-tabbar");
  if (!header) {
    header = document.createElement("div");
    header.id = "app-shell-header";
    header.className = "app-shell-header-slot";
    document.body.prepend(header);
  }
  if (!tabbar) {
    tabbar = document.createElement("div");
    tabbar.id = "app-shell-tabbar";
    tabbar.className = "app-shell-tabbar-slot";
    document.body.append(tabbar);
  }
  return { header, tabbar };
}

function clubSwitcherLabel(state: AppShellState): string {
  const active = state.activeMembership;
  if (!active) return t("home.shell.noClub");
  const name = active.name ?? active.slug ?? t("club.login.unnamedClub");
  if (active.status === "pending") return `${name} · ${t("club.login.statusPending")}`;
  return name;
}

function contextActionsHtml(actions: AppShellContextAction[]): string {
  return actions
    .map((action) => {
      if (action.href) {
        return `<a class="btn-secondary app-shell-context" data-shell-action="${action.id}" href="${action.href}">${action.label}</a>`;
      }
      return `<button type="button" class="btn-secondary app-shell-context" data-shell-action="${action.id}">${action.label}</button>`;
    })
    .join("");
}

function paintShell(state: AppShellState, activePath: string, options: AppShellOptions): void {
  const { header, tabbar } = ensureShellSlots();
  const showClubSwitcher = state.memberships.filter((m) => m.status === "active").length >= 2;
  const isHome = pathIsHome(activePath);
  const isFlights = pathIsFlights(activePath);
  const isAdmin = pathIsAdmin(activePath);
  const isScreen = pathIsScreen(activePath);
  const isAccount = pathIsAccount(activePath);
  const hideUpload = Boolean(options.hideUpload);
  const contextActions = options.contextActions ?? [];
  const pendingBadge =
    state.pendingRequests > 0
      ? `<span class="badge" aria-label="${t("home.shell.pendingBadge", { count: String(state.pendingRequests) })}">${state.pendingRequests}</span>`
      : "";

  header.innerHTML = `
    <header class="app-shell-topbar fv-site-header">
      <a class="app-shell-brand fv-site-brand" href="${ACCOUNT_HOME_PATH}">
        <img class="brand-logo" src="/assets/brand/flightvis-logo.svg" width="36" height="36" alt="" decoding="async" />
        <span>flight_vis</span>
      </a>
      <nav class="app-shell-nav" aria-label="${t("home.shell.mainNavAria")}">
        <a href="${ACCOUNT_HOME_PATH}" class="${navClass(isHome)}" ${ariaCurrent(isHome)}>${t("home.shell.liveMap")}</a>
        <a href="/club-pilot.html" class="${navClass(isFlights)}" ${ariaCurrent(isFlights)}>${t("home.shell.myFlights")}</a>
        ${state.role === "admin" ? `<a href="/club-admin-map.html" class="${navClass(isAdmin)}" ${ariaCurrent(isAdmin)}>${t("home.shell.administer")}${pendingBadge}</a>` : ""}
        ${state.role === "admin" ? `<a href="/club-screen.html" class="${navClass(isScreen)}" ${ariaCurrent(isScreen)}>${t("home.shell.screen")}</a>` : ""}
      </nav>
      <div class="app-shell-actions">
        ${showClubSwitcher ? `<button type="button" class="app-shell-club-chip" id="app-shell-club" aria-haspopup="listbox">${clubSwitcherLabel(state)} ▾</button>` : `<span class="app-shell-club-chip" id="app-shell-club-static">${clubSwitcherLabel(state)}</span>`}
        ${contextActionsHtml(contextActions)}
        ${hideUpload ? "" : `<a class="btn-primary app-shell-upload-desktop" href="${ACCOUNT_HOME_PATH}?upload=1">${t("home.shell.upload")}</a>`}
        <div class="app-shell-menu">
          <button type="button" class="app-shell-avatar" id="app-shell-avatar" aria-haspopup="menu" aria-expanded="false">${state.initials}</button>
          <div id="app-shell-menu-panel" class="app-shell-menu-panel" hidden role="menu">
            <a href="/account.html" role="menuitem">${t("nav.myAccount")}</a>
            <a href="/account-clubs.html" role="menuitem">${t("nav.myClubs")}</a>
            <button type="button" id="app-shell-logout" role="menuitem">${t("pilot.logOut")}</button>
          </div>
        </div>
      </div>
    </header>`;

  const fab = hideUpload
    ? ""
    : `<a class="app-shell-tab app-shell-tab-fab" href="${ACCOUNT_HOME_PATH}?upload=1" aria-label="${t("home.shell.upload")}">↑</a>`;
  tabbar.innerHTML = `
    <nav class="app-shell-tabbar" aria-label="${t("home.shell.mobileNavAria")}">
      <a class="app-shell-tab ${navClass(isHome)}" href="${ACCOUNT_HOME_PATH}" ${ariaCurrent(isHome)}>${t("home.shell.tabMap")}</a>
      <a class="app-shell-tab ${navClass(isFlights)}" href="/club-pilot.html" ${ariaCurrent(isFlights)}>${t("home.shell.tabFlights")}</a>
      ${fab}
      <button type="button" class="app-shell-tab ${navClass(isAccount)}" id="app-shell-tab-account">${t("home.shell.tabAccount")}</button>
    </nav>`;

  const avatar = header.querySelector<HTMLButtonElement>("#app-shell-avatar");
  const menu = header.querySelector<HTMLElement>("#app-shell-menu-panel");
  avatar?.addEventListener("click", () => {
    if (!menu) return;
    const open = menu.hidden;
    menu.hidden = !open;
    avatar.setAttribute("aria-expanded", String(open));
  });
  document.addEventListener(
    "click",
    (e) => {
      if (!menu || !avatar) return;
      if (e.target instanceof Node && (menu.contains(e.target) || avatar.contains(e.target))) return;
      menu.hidden = true;
      avatar.setAttribute("aria-expanded", "false");
    },
    { capture: true },
  );

  header.querySelector("#app-shell-logout")?.addEventListener("click", () => {
    void performAccountLogout();
  });
  tabbar.querySelector("#app-shell-tab-account")?.addEventListener("click", () => {
    avatar?.click();
  });

  const clubBtn = header.querySelector<HTMLButtonElement>("#app-shell-club");
  clubBtn?.addEventListener("click", () => {
    void openClubSwitcher(state, clubBtn);
  });

  for (const action of contextActions) {
    if (!action.onClick) continue;
    header
      .querySelector<HTMLElement>(`[data-shell-action="${action.id}"]`)
      ?.addEventListener("click", (event) => {
        if (action.href) return;
        event.preventDefault();
        action.onClick?.();
      });
  }
}

async function openClubSwitcher(state: AppShellState, anchor: HTMLElement): Promise<void> {
  const actives = state.memberships.filter((m) => m.status === "active");
  if (actives.length < 2) return;
  const existing = document.getElementById("app-shell-club-menu");
  existing?.remove();
  const menu = document.createElement("div");
  menu.id = "app-shell-club-menu";
  menu.className = "app-shell-menu-panel";
  menu.setAttribute("role", "listbox");
  for (const m of actives) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.textContent = m.name ?? m.slug ?? m.id;
    btn.setAttribute("role", "option");
    if (state.activeMembership?.id === m.id) btn.setAttribute("aria-selected", "true");
    btn.addEventListener("click", async () => {
      await fetch("/api/account/switch-club", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        credentials: "same-origin",
        body: JSON.stringify({ membershipId: m.id }),
      });
      clearClubSessionCaches();
      location.reload();
    });
    menu.append(btn);
  }
  const rect = anchor.getBoundingClientRect();
  menu.style.position = "fixed";
  menu.style.top = `${rect.bottom + 4}px`;
  menu.style.left = `${rect.left}px`;
  document.body.append(menu);
  const close = (): void => {
    menu.remove();
    document.removeEventListener("click", close, true);
  };
  window.setTimeout(() => document.addEventListener("click", close, true), 0);
}

export function mountAppShell(
  initial: AppShellState,
  options: AppShellOptions = {},
): AppShellMount {
  const activePath = options.activePath ?? `${location.pathname}`;
  let current = initial;
  let currentOptions = options;
  paintShell(current, activePath, currentOptions);
  return {
    refresh(next) {
      current = { ...current, ...next };
      paintShell(current, activePath, currentOptions);
    },
  };
}

export async function bootAppShell(
  options: AppShellOptions = {},
): Promise<AppShellMount | null> {
  const shell = await loadAppShellState();
  if (!shell) return null;
  return mountAppShell(shell, options);
}

export function bindAppShellMapChrome(mapRoot: HTMLElement | null): () => void {
  if (!mapRoot) return () => {};
  const restore = ensureChromeRestoreButton({
    id: "btn-app-shell-chrome-restore",
    label: "UI",
    ariaLabel: t("home.shell.chromeRestore"),
  });
  const chrome = createChromeAutoHide({
    hiddenClass: APP_SHELL_CHROME_HIDDEN,
    restoreButton: restore,
  });
  const unbindHide = bindPointerMapHide(mapRoot, chrome);
  const unbindReveal = bindTopEdgeReveal(chrome);
  return () => {
    unbindHide();
    unbindReveal();
    chrome.dispose();
  };
}