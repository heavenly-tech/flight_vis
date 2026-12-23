import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  CHROME_MOVE_HIDE_PX,
  CHROME_TOP_REVEAL_PX,
  bindPointerMapHide,
  bindTopEdgeReveal,
  createChromeAutoHide,
  isInTopRevealZone,
  movementExceedsHideThreshold,
} from "./chromeAutoHide";

beforeAll(() => {
  if (typeof globalThis.PointerEvent === "undefined") {
    class TestPointerEvent extends MouseEvent {
      pointerId: number;
      pointerType: string;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 0;
        this.pointerType = init.pointerType ?? "mouse";
      }
    }
    globalThis.PointerEvent = TestPointerEvent as typeof PointerEvent;
  }
});

describe("chromeAutoHide helpers", () => {
  it("detects movement past the hide threshold", () => {
    expect(movementExceedsHideThreshold(0, 0)).toBe(false);
    expect(movementExceedsHideThreshold(CHROME_MOVE_HIDE_PX, 0)).toBe(false);
    expect(movementExceedsHideThreshold(CHROME_MOVE_HIDE_PX + 1, 0)).toBe(true);
  });

  it("detects the top reveal zone", () => {
    expect(isInTopRevealZone(0)).toBe(true);
    expect(isInTopRevealZone(CHROME_TOP_REVEAL_PX)).toBe(true);
    expect(isInTopRevealZone(CHROME_TOP_REVEAL_PX + 1)).toBe(false);
  });
});

describe("createChromeAutoHide", () => {
  afterEach(() => {
    document.body.className = "";
    document.body.replaceChildren();
  });

  it("toggles the hidden class and restore button", () => {
    const restore = document.createElement("button");
    restore.hidden = true;
    const chrome = createChromeAutoHide({
      hiddenClass: "app-shell-chrome-hidden",
      restoreButton: restore,
    });
    chrome.hide();
    expect(document.body.classList.contains("app-shell-chrome-hidden")).toBe(true);
    expect(restore.hidden).toBe(false);
    chrome.show();
    expect(document.body.classList.contains("app-shell-chrome-hidden")).toBe(false);
    expect(restore.hidden).toBe(true);
    chrome.dispose();
  });
});

describe("bindPointerMapHide", () => {
  afterEach(() => {
    document.body.className = "";
    document.body.replaceChildren();
  });

  it("hides chrome after a map drag, not a stationary tap", () => {
    const map = document.createElement("div");
    document.body.append(map);
    const chrome = createChromeAutoHide({ hiddenClass: "app-shell-chrome-hidden" });
    const unbind = bindPointerMapHide(map, chrome);

    map.dispatchEvent(
      new PointerEvent("pointerdown", {
        bubbles: true,
        pointerId: 1,
        clientX: 100,
        clientY: 200,
        button: 0,
      }),
    );
    window.dispatchEvent(
      new PointerEvent("pointermove", {
        bubbles: true,
        pointerId: 1,
        clientX: 100,
        clientY: 200,
      }),
    );
    expect(chrome.isHidden()).toBe(false);

    window.dispatchEvent(
      new PointerEvent("pointermove", {
        bubbles: true,
        pointerId: 1,
        clientX: 100 + CHROME_MOVE_HIDE_PX + 4,
        clientY: 210,
      }),
    );
    expect(chrome.isHidden()).toBe(true);

    unbind();
    chrome.dispose();
  });
});

describe("bindTopEdgeReveal", () => {
  afterEach(() => {
    document.body.className = "";
    document.body.replaceChildren();
    vi.restoreAllMocks();
  });

  it("shows chrome when the mouse enters the top edge while hidden", () => {
    const chrome = createChromeAutoHide({ hiddenClass: "app-shell-chrome-hidden" });
    chrome.hide();
    const unbind = bindTopEdgeReveal(chrome);

    window.dispatchEvent(
      new MouseEvent("mousemove", { bubbles: true, clientX: 40, clientY: CHROME_TOP_REVEAL_PX + 20 }),
    );
    expect(chrome.isHidden()).toBe(true);

    window.dispatchEvent(
      new MouseEvent("mousemove", { bubbles: true, clientX: 40, clientY: 8 }),
    );
    expect(chrome.isHidden()).toBe(false);

    unbind();
    chrome.dispose();
  });

  it("shows chrome on a touch tap near the top while hidden", () => {
    const chrome = createChromeAutoHide({ hiddenClass: "app-shell-chrome-hidden" });
    chrome.hide();
    const unbind = bindTopEdgeReveal(chrome);

    window.dispatchEvent(
      new PointerEvent("pointerdown", {
        bubbles: true,
        pointerId: 3,
        pointerType: "touch",
        clientX: 20,
        clientY: 12,
      }),
    );
    expect(chrome.isHidden()).toBe(false);

    unbind();
    chrome.dispose();
  });
});
