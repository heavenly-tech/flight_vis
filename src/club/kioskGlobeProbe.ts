/** WebGL probe for kiosk map backend selection (kept tiny so prod bundle need not pull Cesium). */
export function probeWebGlAvailable(): boolean {
  if (import.meta.env.VITE_E2E_FORCE_MAP_2D === "1") return false;
  if (
    typeof window !== "undefined" &&
    (window as unknown as { __fvForceKiosk2d?: boolean }).__fvForceKiosk2d === true
  ) {
    return false;
  }
  try {
    const canvas = document.createElement("canvas");
    const gl =
      canvas.getContext("webgl2", { failIfMajorPerformanceCaveat: false }) ??
      canvas.getContext("webgl", { failIfMajorPerformanceCaveat: false }) ??
      canvas.getContext("experimental-webgl");
    return gl !== null;
  } catch {
    return false;
  }
}