import { afterEach, describe, expect, it } from "vitest";
import { e2eGlobeHooksEnabled, markGlobePainted } from "./e2eGlobeHooks";

describe("e2e globe hooks", () => {
  afterEach(() => {
    delete window.__fvE2e;
    window.history.replaceState(null, "", "/");
  });

  it("stays enabled after live navigation strips the query string", () => {
    window.history.replaceState(null, "", "/live/sess-csp?e2eGlobeHooks=1");
    expect(e2eGlobeHooksEnabled()).toBe(true);
    window.__fvE2e = {
      globePainted: false,
      getPerfCommands: () => 1,
      getAircraftPosition: () => null,
    };
    window.history.replaceState(null, "", "/live/sess-csp");
    expect(e2eGlobeHooksEnabled()).toBe(true);
    markGlobePainted();
    expect(window.__fvE2e.globePainted).toBe(true);
  });
});
