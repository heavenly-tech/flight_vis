import { afterEach, describe, expect, it, vi } from "vitest";
import { initI18n } from "../i18n/index";
import { createKioskQrLayoutEditor } from "./kioskQrLayoutEditor";

describe("kioskQrLayoutEditor keyboard editing", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("moves and resizes the QR with arrow and plus/minus keys in edit mode", () => {
    initI18n({ stored: "es" });
    document.body.innerHTML = `<div id="viewport" style="width:800px;height:600px"></div>`;
    const viewport = document.querySelector<HTMLElement>("#viewport")!;
    viewport.getBoundingClientRect = () =>
      ({
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
        width: 800,
        height: 600,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      }) as DOMRect;

    const qrWrap = document.createElement("div");
    const qrImg = document.createElement("img");
    viewport.append(qrWrap, qrImg);

    let layout = { x: 0.5, y: 0.5, size: 0.2, rev: 1, checkinQrVisible: true };
    const setLayout = vi.fn((next: typeof layout) => {
      layout = next;
    });

    const fetchMock = vi.fn(async () => new Response(JSON.stringify(layout), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);

    const editor = createKioskQrLayoutEditor({
      qrWrap,
      qrImg,
      viewport,
      getLayout: () => layout,
      setLayout,
      paintQr: () => {},
      getAspect: () => 16 / 9,
      canEdit: () => true,
      isUnattendedKiosk: () => false,
    });

    editor.setEditMode(true);
    const beforeX = layout.x;
    qrWrap.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }),
    );
    expect(layout.x).toBeGreaterThan(beforeX);

    const beforeSize = layout.size;
    qrWrap.dispatchEvent(
      new KeyboardEvent("keydown", { key: "+", bubbles: true, cancelable: true }),
    );
    expect(layout.size).toBeGreaterThan(beforeSize);
    editor.destroy();
  });

  it("surfaces save errors through onSaveError", async () => {
    initI18n({ stored: "es" });
    document.body.innerHTML = `<div id="viewport" style="width:400px;height:400px"></div>`;
    const viewport = document.querySelector<HTMLElement>("#viewport")!;
    viewport.getBoundingClientRect = () =>
      ({
        left: 0,
        top: 0,
        right: 400,
        bottom: 400,
        width: 400,
        height: 400,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      }) as DOMRect;

    const qrWrap = document.createElement("div");
    const qrImg = document.createElement("img");
    viewport.append(qrWrap, qrImg);

    let layout = { x: 0.2, y: 0.2, size: 0.2, rev: 1, checkinQrVisible: true };
    const onSaveError = vi.fn();

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response("{}", { status: 500 })),
    );
    vi.useFakeTimers();

    const editor = createKioskQrLayoutEditor({
      qrWrap,
      qrImg,
      viewport,
      getLayout: () => layout,
      setLayout: (next) => {
        layout = next;
      },
      paintQr: () => {},
      getAspect: () => 16 / 9,
      canEdit: () => true,
      isUnattendedKiosk: () => false,
      onSaveError,
    });

    editor.setEditMode(true);
    qrWrap.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }),
    );
    await vi.advanceTimersByTimeAsync(500);
    expect(onSaveError).toHaveBeenCalledWith("No se pudo guardar el diseño de la pantalla. Intenta nuevamente.");
    editor.destroy();
    vi.useRealTimers();
  });
});