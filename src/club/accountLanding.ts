import { loginDestinationAfterAccountAuth } from "./safeNext";

export const ACCOUNT_HOME_PATH = "/home.html";

/** Post–account-auth browser landing (honors safe `next`, default map-first home). */
export function accountLoginLandingPath(next: string): string {
  const dest = loginDestinationAfterAccountAuth(next);
  if (dest !== "/") return dest;
  return ACCOUNT_HOME_PATH;
}