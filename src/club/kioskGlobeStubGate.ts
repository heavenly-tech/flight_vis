
export function kioskGlobeE2eStubEnabled(): boolean {
  if (typeof window === "undefined") return false;
  if ((window as unknown as { __fvKioskGlobeStub?: boolean }).__fvKioskGlobeStub === true) {
    return true;
  }
  return new URLSearchParams(window.location.search).get("kioskGlobeStub") === "1";
}