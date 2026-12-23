
export function releaseNoteText(data: { message?: unknown }): string | null {
  const raw = data.message;
  if (typeof raw !== "string") {
    return null;
  }
  const trimmed = raw.trim();
  return trimmed === "" ? null : trimmed;
}
