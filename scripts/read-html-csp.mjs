import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { policyKindForPath, HTML_CSP_ROUTE_TABLE } from "./html-csp-routes.mjs";

const root = path.dirname(fileURLToPath(import.meta.url));
const cspDir = path.resolve(root, "..", "server-rs", "csp");

export function readHtmlStrictCsp() {
  return readFileSync(path.join(cspDir, "html-strict.csp"), "utf8").trim();
}

export function readHtmlMapCsp() {
  return readFileSync(path.join(cspDir, "html-map.csp"), "utf8").trim();
}

export function readHtmlGlobeCsp() {
  return readFileSync(path.join(cspDir, "html-globe.csp"), "utf8").trim();
}

export function readHtmlPageCsp() {
  return readHtmlStrictCsp();
}

export function cspForPath(urlPath) {
  const kind = policyKindForPath(urlPath);
  if (kind === "globe") return readHtmlGlobeCsp();
  if (kind === "map") return readHtmlMapCsp();
  if (kind === "strict") return readHtmlStrictCsp();
  throw new Error(`no HTML CSP mapping for path ${urlPath}`);
}

export function globeE2eCsp() {
  return readHtmlGlobeCsp();
}

export { HTML_CSP_ROUTE_TABLE, policyKindForPath };