import { describe, expect, it } from "vitest";
import { liveResourcePath, normalizeLiveSessions } from "./liveSessions";

const UUID = "11111111-2222-4333-8444-555555555555";

describe("live session list", () => {
  it("treats a missing source as legacy and keeps flight ids on the same routes", () => {
    const sessions = normalizeLiveSessions({
      sessions: [
        {
          id: "sess-1",
          device: "phone",
          phase: "active",
          started_at: 10,
          fix_count: 2,
        },
        {
          id: UUID,
          device: "CC-OWN",
          phase: "active",
          started_at: 11,
          fix_count: 4,
          source: "flight",
        },
        { id: "nope", device: "x", phase: "paused" },
      ],
    });
    expect(sessions.map((session) => session.source)).toEqual(["legacy", "flight"]);
    expect(liveResourcePath(sessions[0]!.id, "fixes")).toBe("/api/live/sess-1/fixes");
    expect(liveResourcePath(sessions[0]!.id, "stream")).toBe("/api/live/sess-1/stream");
    expect(liveResourcePath(sessions[1]!.id, "fixes")).toBe(`/api/live/${UUID}/fixes`);
    expect(liveResourcePath(sessions[1]!.id, "stream")).toBe(`/api/live/${UUID}/stream`);
  });
});
