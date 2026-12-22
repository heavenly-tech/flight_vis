import { describe, expect, it } from "vitest";
import { isValidSlug, slugFromPath } from "./slug";

describe("slug reserved names", () => {
  it("reserves live so /live is not a flight slug", () => {
    expect(isValidSlug("live")).toBe(false);
    expect(isValidSlug("vuelo-5")).toBe(true);
    expect(slugFromPath("/live")).toBeNull();
    expect(slugFromPath("/live/")).toBeNull();
    expect(slugFromPath("/vuelo-5")).toBe("vuelo-5");
  });
});
