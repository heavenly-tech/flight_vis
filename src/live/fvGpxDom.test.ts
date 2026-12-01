import { describe, expect, it } from "vitest";
import { FV_GPX_NS_CANONICAL, fvElementText, pointSpeedText } from "./fvGpxDom";

function trkptXml(inner: string): Element {
  const doc = new DOMParser().parseFromString(
    `<?xml version="1.0"?><gpx xmlns="http://www.topografix.com/GPX/1/1">${inner}</gpx>`,
    "application/xml",
  );
  return doc.getElementsByTagName("trkpt")[0]!;
}

describe("fvGpxDom", () => {
  it("does not treat fv: prefix as fv namespace when URI is unknown", () => {
    const el = trkptXml(
      `<trkpt xmlns:fv="http://example.com/wrong"><extensions><fv:speed>88</fv:speed></extensions></trkpt>`,
    );
    expect(fvElementText(el, "speed")).toBeNull();
    expect(pointSpeedText(el)).toBeNull();
  });

  it("reads speed by canonical URI regardless of prefix", () => {
    const el = trkptXml(
      `<trkpt xmlns:hx="${FV_GPX_NS_CANONICAL}"><extensions><hx:speed>12.3</hx:speed></extensions></trkpt>`,
    );
    expect(pointSpeedText(el)).toBe("12.3");
  });
});