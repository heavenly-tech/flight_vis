/** Canonical and legacy flight_vis GPX extension namespaces. */
export const FV_GPX_NS_CANONICAL = "https://flight.heavenly.cl/xmlns/gpx/1";
export const FV_GPX_NS_LEGACY = "http://flight_vis.local/gpx/1";

export const FV_GPX_XMLNS_ATTR = `xmlns:fv="${FV_GPX_NS_CANONICAL}"`;

function gpxChildText(el: Element, tag: string): string | null {
  const node = el.getElementsByTagName(tag)[0];
  return node?.textContent?.trim() || null;
}

/** Local name in either fv namespace URI, then `fv:` prefix fallback. */
export function fvElementText(el: Element, localName: string): string | null {
  for (const ns of [FV_GPX_NS_CANONICAL, FV_GPX_NS_LEGACY]) {
    const node = el.getElementsByTagNameNS(ns, localName)[0];
    const text = node?.textContent?.trim();
    if (text) return text;
  }
  const prefixed = el.getElementsByTagName(`fv:${localName}`)[0];
  return prefixed?.textContent?.trim() ?? null;
}

/** GPX 1.1 bare `<speed>` or `fv:speed` (any prefix bound to an fv URI). */
export function pointSpeedText(el: Element): string | null {
  return gpxChildText(el, "speed") ?? fvElementText(el, "speed");
}

export function pointCourseText(el: Element): string | null {
  return gpxChildText(el, "course") ?? fvElementText(el, "course");
}