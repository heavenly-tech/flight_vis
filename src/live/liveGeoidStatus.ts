export function liveStatusAfterStreamOpen(geoidReady: boolean, geoidPendingMsg: string): string | null {
  return geoidReady ? null : geoidPendingMsg;
}