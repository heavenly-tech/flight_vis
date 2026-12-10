export type GlobeDisclosureMenu = {
  trigger: HTMLButtonElement;
  panel: HTMLElement;
  isOpen: () => boolean;
  setOpen: (open: boolean) => void;
};

function focusableIn(root: HTMLElement): HTMLElement[] {
  return Array.from(
    root.querySelectorAll<HTMLElement>(
      'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
    ),
  ).filter((el) => !el.hidden && el.getClientRects().length > 0);
}

export function bindGlobeDisclosureMenus(menus: GlobeDisclosureMenu[]): void {
  for (const menu of menus) {
    const triggerId = menu.trigger.id;
    menu.trigger.setAttribute("aria-haspopup", "true");
    if (triggerId) {
      menu.panel.setAttribute("role", "region");
      menu.panel.setAttribute("aria-labelledby", triggerId);
    }
  }

  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    for (const menu of menus) {
      if (!menu.isOpen()) continue;
      event.preventDefault();
      menu.setOpen(false);
      menu.trigger.focus();
      return;
    }
  });
}

export function focusFirstMenuItem(panel: HTMLElement): void {
  focusableIn(panel)[0]?.focus();
}

export function closeOtherDisclosureMenus(menus: GlobeDisclosureMenu[], keep: GlobeDisclosureMenu): void {
  for (const menu of menus) {
    if (menu !== keep && menu.isOpen()) menu.setOpen(false);
  }
}