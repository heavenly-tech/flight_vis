import { normalizeAdminPathname } from "./adminCommon";

export type AdminRouteId =
  | "types"
  | "tails"
  | "pilots"
  | "requests"
  | "checkouts"
  | "map"
  | "settings"
  | "kiosk";

export type AdminRoute = {
  id: AdminRouteId;
  path: string;
  hub: boolean;
  titleKey: string;
};

export const ADMIN_ROUTES: readonly AdminRoute[] = [
  { id: "types", path: "/club-admin-types.html", hub: false, titleKey: "nav.types" },
  { id: "tails", path: "/club-admin-tails.html", hub: false, titleKey: "nav.tails" },
  { id: "pilots", path: "/club-admin-pilots.html", hub: false, titleKey: "nav.pilots" },
  { id: "requests", path: "/club-admin-requests.html", hub: false, titleKey: "nav.requests" },
  {
    id: "checkouts",
    path: "/club-admin-checkouts.html",
    hub: false,
    titleKey: "nav.checkouts",
  },
  { id: "map", path: "/club-admin-map.html", hub: true, titleKey: "admin.clubHubMapTitle" },
  {
    id: "settings",
    path: "/club-admin-settings.html",
    hub: true,
    titleKey: "admin.settingsTitle",
  },
  { id: "kiosk", path: "/club-admin-kiosk.html", hub: true, titleKey: "admin.kioskAdminTitle" },
] as const;

const BY_PATH = new Map(ADMIN_ROUTES.map((r) => [r.path, r]));

export function adminRouteFromPath(pathname: string): AdminRoute | null {
  const norm = normalizeAdminPathname(pathname);
  if (norm === "/club-admin-checkin-qr.html") {
    return BY_PATH.get("/club-admin-kiosk.html") ?? null;
  }
  return BY_PATH.get(norm) ?? null;
}

export function isAdminSpaPath(pathname: string): boolean {
  return adminRouteFromPath(pathname) != null;
}
