/** Same rules as `auth::safe_next` in the Rust API (open redirect hardening). */
function percentDecodePath(input: string): string {
  let out = "";
  for (let i = 0; i < input.length; i += 1) {
    const c = input[i];
    if (c === "%" && i + 2 < input.length) {
      const hex = input.slice(i + 1, i + 3);
      const code = Number.parseInt(hex, 16);
      if (!Number.isNaN(code)) {
        out += String.fromCharCode(code);
        i += 2;
        continue;
      }
    }
    out += c;
  }
  return out;
}

function hasUnsafePathChars(s: string): boolean {
  for (let i = 0; i < s.length; i += 1) {
    const code = s.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return true;
  }
  return s.includes("\\");
}

const LEGACY_KIOSK_LAYOUT_ADMIN = "/club-admin-kiosk-layout.html";

export function safeNextPath(input: string): string {
  const raw = input.trim();
  const value = percentDecodePath(raw);
  if (hasUnsafePathChars(raw) || hasUnsafePathChars(value)) return "/";
  if (!value.startsWith("/") || value.startsWith("//")) return "/";
  if (value.includes("://")) return "/";
  if (value === "/login" || value.startsWith("/login?")) return "/";
  if (value === "/login.html" || value.startsWith("/login.html?")) return "/";
  if (value === "/login/legacy" || value.startsWith("/login/legacy?")) return "/";
  if (value === "/login-legacy.html" || value.startsWith("/login-legacy.html?")) return "/";
  if (value === "/club-login.html" || value.startsWith("/club-login.html?")) return "/";
  return value;
}

/** Maps removed admin URLs to their live club-screen equivalent (post account login). */
export function loginDestinationAfterAccountAuth(input: string): string {
  const safe = safeNextPath(input);
  if (safe === LEGACY_KIOSK_LAYOUT_ADMIN) {
    return "/club-screen.html?layoutEdit=1";
  }
  if (safe.startsWith(`${LEGACY_KIOSK_LAYOUT_ADMIN}?`)) {
    const query = safe.slice(LEGACY_KIOSK_LAYOUT_ADMIN.length + 1);
    return `/club-screen.html?layoutEdit=1&${query}`;
  }
  return safe;
}

export function clubStaffLoginRedirectUrl(next?: string): string {
  const dest = safeNextPath(
    next ?? `${window.location.pathname}${window.location.search}`,
  );
  return `/login?${new URLSearchParams({ next: dest })}`;
}

export function pilotLoginRedirectUrl(next?: string): string {
  return clubStaffLoginRedirectUrl(next);
}

/** @deprecated use {@link clubStaffLoginRedirectUrl} */
export function clubLoginRedirectUrl(next?: string): string {
  return clubStaffLoginRedirectUrl(next);
}

/** Club admin pages: unauthenticated users land on club login with return URL. */
export function redirectToClubLogin(next?: string): void {
  window.location.replace(clubLoginRedirectUrl(next));
}