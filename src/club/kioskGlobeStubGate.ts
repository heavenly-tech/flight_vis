/**
 * Runtime-only opt-in to the WebGL-free kiosk globe stub (Playwright or manual).
 * Never enabled in production unless a test explicitly sets the query flag or hook.
 */
export function kioskGlobeE2eStubEnabled(): boolean {
  if (typeof window === "undefined") return false;
  if ((window as unknown as { __fvKioskGlobeStub?: boolean }).__fvKioskGlobeStub === true) {
    return true;
  }
  return new URLSearchParams(window.location.search).get("kioskGlobeStub") === "1";
}