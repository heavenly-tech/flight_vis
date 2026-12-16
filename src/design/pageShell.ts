import { t } from "../i18n/index";

/** Ensure the shared skip link targets the page main landmark. */
export function wireSkipLink(mainId = "main-content"): void {
  const link = document.querySelector<HTMLAnchorElement>(".fv-skip-link");
  if (link) link.href = `#${mainId}`;
}

/** Set document title from a single i18n key (per-page shell convention). */
export function setPageTitle(key: string): void {
  document.title = t(key);
  const titleEl = document.querySelector<HTMLTitleElement>("title[data-i18n]");
  if (titleEl) titleEl.dataset.i18n = key;
}