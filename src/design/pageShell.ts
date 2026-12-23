import { t } from "../i18n/index";

export function wireSkipLink(mainId = "main-content"): void {
  const link = document.querySelector<HTMLAnchorElement>(".fv-skip-link");
  if (link) link.href = `#${mainId}`;
}

export function setPageTitle(key: string): void {
  document.title = t(key);
  const titleEl = document.querySelector<HTMLTitleElement>("title[data-i18n]");
  if (titleEl) titleEl.dataset.i18n = key;
}