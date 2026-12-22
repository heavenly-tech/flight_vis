import type { AdminRouteId } from "./adminRoutes";

const cache = new Map<AdminRouteId, unknown>();

export function getTabCache<T>(id: AdminRouteId): T | undefined {
  return cache.get(id) as T | undefined;
}

export function setTabCache(id: AdminRouteId, data: unknown): void {
  cache.set(id, data);
}

export function invalidateTabCache(id: AdminRouteId | "all" = "all"): void {
  if (id === "all") {
    cache.clear();
    return;
  }
  cache.delete(id);
}

export function resetAdminTabCacheForTests(): void {
  cache.clear();
}
