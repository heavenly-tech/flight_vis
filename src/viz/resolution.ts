export const QUALITY_LEVELS = [
  { pixelCap: 1.5, sse: 4 },
  { pixelCap: 1.25, sse: 6 },
  { pixelCap: 1.0, sse: 8 },
] as const;

export function resolutionScaleForLevel(
  pixelCap: number,
  devicePixelRatio: number = typeof globalThis !== "undefined"
    ? (globalThis as Window & typeof globalThis).devicePixelRatio || 1
    : 1,
): number {
  const dpr = Math.max(1, devicePixelRatio);
  const capped = Math.min(pixelCap, dpr);
  return Math.max(1, capped);
}