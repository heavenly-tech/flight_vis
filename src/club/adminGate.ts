import { getClubMe, isStaffRole } from "./clubSession";
import { redirectToClubLogin } from "./safeNext";

export async function ensureClubAdminOrRedirect(): Promise<boolean> {
  const me = await getClubMe();
  if (!me?.pilot || !isStaffRole(me.pilot.role)) {
    redirectToClubLogin();
    return false;
  }
  return true;
}
