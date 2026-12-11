import { describe, expect, it } from "vitest";
import { accountLoginLandingPath, ACCOUNT_HOME_PATH } from "./accountLanding";

describe("accountLoginLandingPath", () => {
  it("lands on home when next is /", () => {
    expect(accountLoginLandingPath("/")).toBe(ACCOUNT_HOME_PATH);
    expect(accountLoginLandingPath("")).toBe(ACCOUNT_HOME_PATH);
  });

  it("honors safe next destinations", () => {
    expect(accountLoginLandingPath("/club-admin-map.html")).toBe("/club-admin-map.html");
    expect(accountLoginLandingPath("/vuelo-5")).toBe("/vuelo-5");
  });
});