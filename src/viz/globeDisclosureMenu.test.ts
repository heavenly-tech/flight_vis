import { describe, expect, it, vi } from "vitest";
import { bindGlobeDisclosureMenus, type GlobeDisclosureMenu } from "./globeDisclosureMenu";

function makeMenu(openStart = false): GlobeDisclosureMenu & { panelHidden: boolean } {
  const trigger = document.createElement("button");
  const panel = document.createElement("div");
  const item = document.createElement("button");
  item.textContent = "item";
  panel.append(item);
  let open = openStart;
  let panelHidden = !openStart;
  return {
    trigger,
    panel,
    panelHidden,
    isOpen: () => open,
    setOpen: (next) => {
      open = next;
      panelHidden = !next;
      panel.hidden = panelHidden;
      trigger.setAttribute("aria-expanded", String(next));
    },
  };
}

describe("bindGlobeDisclosureMenus", () => {
  it("closes open menu on Escape and returns focus to trigger", () => {
    const menu = makeMenu(true);
    menu.panel.hidden = false;
    document.body.append(menu.trigger, menu.panel);
    bindGlobeDisclosureMenus([menu]);
    menu.trigger.focus();

    const event = new KeyboardEvent("keydown", { key: "Escape", bubbles: true });
    document.dispatchEvent(event);

    expect(menu.isOpen()).toBe(false);
    expect(document.activeElement).toBe(menu.trigger);
  });

  it("sets disclosure region semantics on trigger and panel", () => {
    const menu = makeMenu(false);
    menu.trigger.id = "btn-test-menu";
    bindGlobeDisclosureMenus([menu]);
    expect(menu.trigger.getAttribute("aria-haspopup")).toBe("true");
    expect(menu.panel.getAttribute("role")).toBe("region");
    expect(menu.panel.getAttribute("aria-labelledby")).toBe("btn-test-menu");
  });
});