import { ALT_REF_WGS84_ELLIPSOID, type LiveFix } from "./types";
import { fvElementText, pointSpeedText } from "./fvGpxDom";

export function trackPointGpxLines(p: {
  lat: number;
  lon: number;
  time: number;
  speedMps: number;
  altEllipsoid: number;
  /** Omitted unless EGM96 was applied (never write ellipsoid into fv:msl). */
  altMsl?: number;
  accuracyM?: number;
}): string {
  const ext: string[] = [`        <fv:altRef>${ALT_REF_WGS84_ELLIPSOID}</fv:altRef>`];
  if (p.altMsl != null && Number.isFinite(p.altMsl)) {
    ext.push(`        <fv:msl>${p.altMsl.toFixed(2)}</fv:msl>`);
  }
  if (p.accuracyM != null && Number.isFinite(p.accuracyM)) {
    ext.push(`        <fv:accuracy>${p.accuracyM.toFixed(1)}</fv:accuracy>`);
  }
  if (Number.isFinite(p.speedMps)) {
    ext.push(`        <fv:speed>${p.speedMps.toFixed(3)}</fv:speed>`);
  }
  const extensions =
    ext.length > 0
      ? `\n      <extensions>\n${ext.join("\n")}\n      </extensions>`
      : "";
  return `      <trkpt lat="${p.lat}" lon="${p.lon}">
        <ele>${p.altEllipsoid.toFixed(2)}</ele>
        <time>${new Date(p.time).toISOString()}</time>${extensions}
      </trkpt>`;
}

export function liveFixesFromGpx(xml: string): LiveFix[] {
  const doc = new DOMParser().parseFromString(xml, "application/xml");
  const pts = [...doc.getElementsByTagName("trkpt"), ...doc.getElementsByTagName("rtept")];
  const fixes: LiveFix[] = [];
  for (const el of pts) {
    const lat = Number(el.getAttribute("lat"));
    const lon = Number(el.getAttribute("lon"));
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) continue;
    const timeText = el.getElementsByTagName("time")[0]?.textContent?.trim();
    const t = timeText ? Date.parse(timeText) : Number.NaN;
    if (!Number.isFinite(t)) continue;
    const ele = Number(el.getElementsByTagName("ele")[0]?.textContent ?? "0");
    const mslText = fvElementText(el, "msl");
    const altRef = fvElementText(el, "altRef");
    const speedText = pointSpeedText(el);
    const accText = fvElementText(el, "accuracy");
    const fix: LiveFix = { t, lat, lon };
    if (altRef === ALT_REF_WGS84_ELLIPSOID || mslText != null) {
      if (Number.isFinite(ele)) {
        fix.alt = ele;
        fix.alt_ref = ALT_REF_WGS84_ELLIPSOID;
      }
    } else if (Number.isFinite(ele)) {
      fix.alt = ele;
    }
    if (speedText) {
      const speed = Number(speedText);
      if (Number.isFinite(speed)) fix.speed = speed;
    }
    if (accText) {
      const accuracy = Number(accText);
      if (Number.isFinite(accuracy)) fix.accuracy = accuracy;
    }
    fixes.push(fix);
  }
  return fixes.sort((a, b) => a.t - b.t);
}