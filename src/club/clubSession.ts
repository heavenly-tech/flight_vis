export type ClubMeResponse = {
  pilot?: { name?: string; role?: string; status?: string; email?: string; licenseNo?: string } | null;
  clubName?: string | null;
  clubSlug?: string | null;
  clubDefaultLocale?: string;
  clubTrailMinutesDefault?: number;
  clubShowNearbyPublic?: boolean;
  clubNearbyPublicRadiusKm?: number;
  email_verified?: boolean;
  [key: string]: unknown;
};

export type PendingCounts = {
  pilots: number;
  accessRequests: number;
};

export type ShellCachePayload = {
  email: string;
  initials: string;
  role: "pilot" | "admin" | "noclub" | "pending";
  activeMembershipId: string | null;
  memberships: unknown[];
  pendingRequests: number;
  auth: {
    authenticated: boolean;
    configured: boolean;
    canManageLibrary: boolean;
  };
  clubName?: string | null;
  clubSlug?: string | null;
};

const CLUB_ME_KEY = "fv-club-me-cache";
const SHELL_KEY = "fv-shell-cache";
const CACHE_TTL_MS = 30_000;

let clubMePromise: Promise<ClubMeResponse | null> | null = null;
let pendingCountsPromise: Promise<PendingCounts | null> | null = null;

type CacheEnvelope<T> = { at: number; value: T };

function readSessionCache<T>(key: string): T | null {
  try {
    const raw = sessionStorage.getItem(key);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as CacheEnvelope<T>;
    if (!parsed || typeof parsed.at !== "number") return null;
    if (Date.now() - parsed.at > CACHE_TTL_MS) return null;
    return parsed.value;
  } catch {
    return null;
  }
}

function writeSessionCache<T>(key: string, value: T): void {
  try {
    const envelope: CacheEnvelope<T> = { at: Date.now(), value };
    sessionStorage.setItem(key, JSON.stringify(envelope));
  } catch {
    /* quota / private mode */
  }
}

export function clearClubSessionCaches(): void {
  clubMePromise = null;
  pendingCountsPromise = null;
  try {
    sessionStorage.removeItem(CLUB_ME_KEY);
    sessionStorage.removeItem(SHELL_KEY);
  } catch {
    /* ignore */
  }
}

export function peekCachedClubMe(): ClubMeResponse | null {
  return readSessionCache<ClubMeResponse>(CLUB_ME_KEY);
}

export function peekCachedShell(): ShellCachePayload | null {
  return readSessionCache<ShellCachePayload>(SHELL_KEY);
}

export function writeCachedShell(value: ShellCachePayload): void {
  writeSessionCache(SHELL_KEY, value);
}

export function resetClubSessionForTests(): void {
  clearClubSessionCaches();
}

export function getClubMe(opts?: { force?: boolean }): Promise<ClubMeResponse | null> {
  if (!opts?.force && clubMePromise) return clubMePromise;
  const cached = !opts?.force ? peekCachedClubMe() : null;
  clubMePromise = (async () => {
    if (cached) {
      void refreshClubMeInBackground();
      return cached;
    }
    return fetchClubMe();
  })();
  return clubMePromise;
}

async function fetchClubMe(): Promise<ClubMeResponse | null> {
  try {
    const res = await fetch("/api/club/me", { credentials: "same-origin" });
    if (!res.ok) return null;
    const me = (await res.json()) as ClubMeResponse;
    writeSessionCache(CLUB_ME_KEY, me);
    return me;
  } catch {
    return null;
  }
}

function refreshClubMeInBackground(): void {
  void fetchClubMe().then((me) => {
    if (me) clubMePromise = Promise.resolve(me);
  });
}

export function invalidateClubMe(): void {
  clubMePromise = null;
  try {
    sessionStorage.removeItem(CLUB_ME_KEY);
  } catch {
    /* ignore */
  }
}

export function getPendingCounts(opts?: { force?: boolean }): Promise<PendingCounts | null> {
  if (!opts?.force && pendingCountsPromise) return pendingCountsPromise;
  pendingCountsPromise = (async () => {
    try {
      const res = await fetch("/api/admin/pending-counts", { credentials: "same-origin" });
      if (!res.ok) return null;
      return (await res.json()) as PendingCounts;
    } catch {
      return null;
    }
  })();
  return pendingCountsPromise;
}

export function invalidatePendingCounts(): void {
  pendingCountsPromise = null;
}

export function isStaffRole(role: string | undefined | null): boolean {
  return role === "admin" || role === "staff";
}
