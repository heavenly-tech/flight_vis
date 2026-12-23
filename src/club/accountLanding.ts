import { loginDestinationAfterAccountAuth } from "./safeNext";

export const ACCOUNT_HOME_PATH = "/home.html";

export function accountLoginLandingPath(next: string): string {
  const dest = loginDestinationAfterAccountAuth(next);
  if (dest !== "/") return dest;
  return ACCOUNT_HOME_PATH;
}