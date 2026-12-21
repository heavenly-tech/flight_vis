
import { redirectToClubLogin } from "./safeNext";

export async function ensureClubAdminOrRedirect(): Promise<boolean> {
  let me: { pilot?: { role?: string } | null };
  try {
    const res = await fetch("/api/club/me", { credentials: "same-origin" });
    if (!res.ok) {
      redirectToClubLogin();
      return false;
    }
    me = (await res.json()) as { pilot?: { role?: string } | null };
  } catch {
    redirectToClubLogin();
    return false;
  }
  if (
    !me.pilot ||
    (me.pilot.role !== "admin" && me.pilot.role !== "staff")
  ) {
    redirectToClubLogin();
    return false;
  }
  return true;
}