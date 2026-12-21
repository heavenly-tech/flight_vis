import {
  cspForPath,
  policyKindForPath,
  readHtmlGlobeCsp,
  readHtmlMapCsp,
  readHtmlStrictCsp,
  HTML_CSP_ROUTE_TABLE,
} from "../scripts/read-html-csp.mjs";

export const HTML_STRICT_CSP = readHtmlStrictCsp();

export const HTML_MAP_CSP = readHtmlMapCsp();

export const HTML_GLOBE_CSP = readHtmlGlobeCsp();

export const HTML_PAGE_CSP = HTML_STRICT_CSP;

export function expectedCspForPath(path: string): string {
  return cspForPath(path);
}

export { HTML_CSP_ROUTE_TABLE, policyKindForPath };