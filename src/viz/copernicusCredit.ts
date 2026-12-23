import { t } from "../i18n/index";

export function mountCopernicusDemCredit(container: ParentNode): HTMLElement {
  const existing = container.querySelector<HTMLElement>("[data-copernicus-dem-credit]");
  const line = existing ?? document.createElement("div");
  line.dataset.copernicusDemCredit = "true";
  line.dataset.i18n = "globe.copernicusDemCredit";
  line.textContent = t("globe.copernicusDemCredit");
  if (!existing) container.append(line);
  return line;
}
