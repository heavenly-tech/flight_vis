import { getAuth, type AuthStatus } from "../api";

export const GLOBE_LOADING_WATCHDOG_MS = 15_000;

declare global {
  interface Window {
    __fvGlobeLoadingWatchdogMs?: number;
  }
}

export type GlobeSession = { loggedIn: boolean; clubAdmin: boolean };

export function isGlobeSignedIn(
  session: Pick<GlobeSession, "loggedIn">,
  auth: Pick<AuthStatus, "authenticated">,
): boolean {
  return session.loggedIn || auth.authenticated;
}

export function resolveGlobeLoadingWatchdogMs(
  win: Window & { __fvGlobeLoadingWatchdogMs?: number } = window,
): number {
  const override = win.__fvGlobeLoadingWatchdogMs;
  if (typeof override === "number" && Number.isFinite(override) && override > 0) {
    return override;
  }
  return GLOBE_LOADING_WATCHDOG_MS;
}

export function startGlobeLoadingWatchdog(opts: {
  ms?: number;
  isLoading: () => boolean;
  onStall: () => void;
}): { clear: () => void } {
  const ms = opts.ms ?? resolveGlobeLoadingWatchdogMs();
  const timer = window.setTimeout(() => {
    if (opts.isLoading()) opts.onStall();
  }, ms);
  return {
    clear: () => window.clearTimeout(timer),
  };
}

export type GlobeBootFailureKind = "error" | "stall";

export function showGlobeBootFailure(opts: {
  kind: GlobeBootFailureKind;
  message: string;
  reloadLabel: string;
  setGlobeLoading: (loading: boolean) => void;
  errorRoot: HTMLElement;
  messageEl: HTMLElement;
  reloadBtn: HTMLButtonElement;
}): void {
  opts.setGlobeLoading(false);
  opts.messageEl.textContent = opts.message;
  opts.reloadBtn.textContent = opts.reloadLabel;
  opts.errorRoot.hidden = false;
  opts.reloadBtn.onclick = () => {
    window.location.reload();
  };
}

export function installGlobeBootFailureListeners(opts: {
  shouldHandle: () => boolean;
  onFailure: (kind: GlobeBootFailureKind, reason: unknown) => void;
}): () => void {
  const onRejection = (event: PromiseRejectionEvent) => {
    if (!opts.shouldHandle()) return;
    opts.onFailure("error", event.reason);
  };
  const onError = (event: ErrorEvent) => {
    if (!opts.shouldHandle()) return;
    opts.onFailure("error", event.error ?? event.message);
  };
  window.addEventListener("unhandledrejection", onRejection);
  window.addEventListener("error", onError);
  return () => {
    window.removeEventListener("unhandledrejection", onRejection);
    window.removeEventListener("error", onError);
  };
}

export async function loadGlobeAuthSession(opts?: {
  getAuth?: () => Promise<AuthStatus>;
  fetchImpl?: typeof fetch;
}): Promise<{ auth: AuthStatus; session: GlobeSession }> {
  const fetchAuth = opts?.getAuth ?? getAuth;
  const fetchImpl = opts?.fetchImpl ?? fetch;

  let auth: AuthStatus;
  try {
    auth = await fetchAuth();
  } catch {
    auth = { authenticated: false, configured: true, canManageLibrary: false };
  }

  let session: GlobeSession = { loggedIn: false, clubAdmin: false };
  try {
    const [accountRes, clubRes] = await Promise.all([
      fetchImpl("/api/account/me", { credentials: "same-origin" }),
      fetchImpl("/api/club/me", { credentials: "same-origin" }),
    ]);
    let clubPilot: { role: string } | null = null;
    if (clubRes.ok) {
      const clubMe = (await clubRes.json()) as { pilot: { role: string } | null };
      clubPilot = clubMe.pilot;
    }
    session = {
      loggedIn: accountRes.ok || clubPilot !== null,
      clubAdmin: clubPilot?.role === "admin",
    };
  } catch {
    session = { loggedIn: false, clubAdmin: false };
  }

  return { auth, session };
}
