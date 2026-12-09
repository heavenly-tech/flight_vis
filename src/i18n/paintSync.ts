/**
 * Synchronous locale paint before page modules boot (strict CSP — external module only).
 */
import { applyI18nDocument, initI18n } from "./index";

initI18n();
applyI18nDocument();
document.documentElement.classList.add("fv-i18n-painted");