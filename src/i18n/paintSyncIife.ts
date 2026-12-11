/**
 * Blocking IIFE entry (bundled to /i18n-paint.js). Paints locale before first paint on shell pages.
 */
import { applyI18nDocument, initI18n } from "./index";

document.documentElement.classList.add("js");

const REVEAL_CLASS = "fv-i18n-painted";
const FALLBACK_MS = 2000;

function revealDocument(): void {
  document.documentElement.classList.add(REVEAL_CLASS);
}

function paintLocale(): void {
  initI18n();
  applyI18nDocument();
  revealDocument();
}

try {
  paintLocale();
} catch {
  revealDocument();
}

globalThis.setTimeout(revealDocument, FALLBACK_MS);