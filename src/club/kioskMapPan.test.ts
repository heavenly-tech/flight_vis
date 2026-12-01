import { describe, expect, it, vi } from "vitest";
import { createKioskMapPanController, KIOSK_MAP_FOLLOW_IDLE_MS } from "./kioskMapPan";

describe("kioskMapPan", () => {
  it("resumes follow after idle timeout", () => {
    vi.useFakeTimers();
    const host = document.createElement("div");
    host.setAttribute("data-testid", "kiosk-map");
    host.dataset.autoCenterLat = "-33.45";
    host.dataset.autoCenterLon = "-70.65";
    host.dataset.autoZoom = "12";
    document.body.appendChild(host);

    let paused = false;
    const ctrl = createKioskMapPanController({
      followIdleMs: 500,
      onFollowPausedChange: (p) => {
        paused = p;
      },
    });
    ctrl.bind(host);

    host.dispatchEvent(new WheelEvent("wheel", { deltaY: 120, bubbles: true, cancelable: true }));
    expect(ctrl.isFollowPaused()).toBe(true);
    expect(paused).toBe(true);

    vi.advanceTimersByTime(500);
    expect(ctrl.isFollowPaused()).toBe(false);
    expect(paused).toBe(false);

    ctrl.unbind();
    host.remove();
    vi.useRealTimers();
    expect(KIOSK_MAP_FOLLOW_IDLE_MS).toBe(60_000);
  });

  it("double-click zooms in and pauses follow", () => {
    const host = document.createElement("div");
    host.setAttribute("data-testid", "kiosk-map");
    host.style.width = "800px";
    host.style.height = "600px";
    host.dataset.autoCenterLat = "-33.45";
    host.dataset.autoCenterLon = "-70.65";
    host.dataset.autoZoom = "12";
    document.body.appendChild(host);

    const ctrl = createKioskMapPanController();
    ctrl.bind(host);

    const beforeZoom = Number(host.dataset.autoZoom);
    host.dispatchEvent(
      new MouseEvent("dblclick", {
        bubbles: true,
        cancelable: true,
        clientX: 420,
        clientY: 320,
      }),
    );

    expect(ctrl.isFollowPaused()).toBe(true);
    const manual = ctrl.getManualView();
    expect(manual).not.toBeNull();
    expect(manual!.zoom).toBeGreaterThan(beforeZoom);

    ctrl.unbind();
    host.remove();
  });
});