import type { LiveSessionSummary, LiveSource, SessionPhase } from "./types";

export function liveResourcePath(id: string, kind: "fixes" | "stream"): string {
  return `/api/live/${encodeURIComponent(id)}/${kind}`;
}

/** Absent or unknown `source` stays `legacy` so current main responses keep working. */
export function normalizeLiveSource(raw: unknown): LiveSource {
  return raw === "flight" ? "flight" : "legacy";
}

export function normalizeLiveSession(raw: unknown): LiveSessionSummary | null {
  if (!raw || typeof raw !== "object") return null;
  const rec = raw as Record<string, unknown>;
  if (typeof rec.id !== "string" || rec.id.trim() === "") return null;
  const phase: SessionPhase | null =
    rec.phase === "active" || rec.phase === "ended" ? rec.phase : null;
  if (!phase) return null;
  return {
    id: rec.id,
    device: typeof rec.device === "string" ? rec.device : "",
    phase,
    started_at: typeof rec.started_at === "number" && Number.isFinite(rec.started_at) ? rec.started_at : 0,
    ended_at: typeof rec.ended_at === "number" && Number.isFinite(rec.ended_at) ? rec.ended_at : null,
    last_fix_at:
      typeof rec.last_fix_at === "number" && Number.isFinite(rec.last_fix_at) ? rec.last_fix_at : null,
    fix_count: typeof rec.fix_count === "number" && Number.isFinite(rec.fix_count) ? rec.fix_count : 0,
    source: normalizeLiveSource(rec.source),
  };
}

export function normalizeLiveSessions(body: unknown): LiveSessionSummary[] {
  if (!body || typeof body !== "object") return [];
  const sessions = (body as { sessions?: unknown }).sessions;
  if (!Array.isArray(sessions)) return [];
  const out: LiveSessionSummary[] = [];
  for (const item of sessions) {
    const session = normalizeLiveSession(item);
    if (session) out.push(session);
  }
  return out;
}
