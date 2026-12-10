/** Seeded disk-library slug shipped with every server boot (`store::seed`). */
export const DEMO_FLIGHT_SLUG = "vuelo-5";

const STORAGE_PREFIX = "fv-home-demo-visible:";

export function isDemoFlightSlug(slug: string): boolean {
  return slug.trim().toLowerCase() === DEMO_FLIGHT_SLUG;
}

export function demoVisibilityStorageKey(accountId: string | null | undefined): string {
  const id = typeof accountId === "string" ? accountId.trim() : "";
  return id ? `${STORAGE_PREFIX}${id}` : `${STORAGE_PREFIX}anonymous`;
}

/** Default true: demo is shown until the user hides it. */
export function readDemoFlightVisible(accountId: string | null | undefined): boolean {
  try {
    const raw = localStorage.getItem(demoVisibilityStorageKey(accountId));
    if (raw === "0" || raw === "false") return false;
    if (raw === "1" || raw === "true") return true;
  } catch {
    /* private mode */
  }
  return true;
}

export function writeDemoFlightVisible(accountId: string | null | undefined, visible: boolean): void {
  try {
    localStorage.setItem(demoVisibilityStorageKey(accountId), visible ? "1" : "0");
  } catch {
    /* ignore */
  }
}

/** Logged-out visitors still get the bundled demo on `/`; accounts can opt out. */
export function globeDemoFallbackEnabled(loggedIn: boolean, accountId: string | null): boolean {
  if (!loggedIn) return true;
  return readDemoFlightVisible(accountId);
}