export const CHROME_MOVE_HIDE_PX = 12;
export const CHROME_TOP_REVEAL_PX = 56;

export function movementExceedsHideThreshold(
  dx: number,
  dy: number,
  thresholdPx = CHROME_MOVE_HIDE_PX,
): boolean {
  return dx * dx + dy * dy > thresholdPx * thresholdPx;
}

export function isInTopRevealZone(clientY: number, zonePx = CHROME_TOP_REVEAL_PX): boolean {
  return clientY <= zonePx;
}

export type ChromeAutoHide = {
  hide: () => void;
  show: () => void;
  isHidden: () => boolean;
  dispose: () => void;
};

export type ChromeAutoHideOptions = {
  hiddenClass: string;
  target?: HTMLElement;
  restoreButton?: HTMLButtonElement | null;
  onChange?: (hidden: boolean) => void;
};

export function createChromeAutoHide(opts: ChromeAutoHideOptions): ChromeAutoHide {
  const target = opts.target ?? document.body;
  const restore = opts.restoreButton ?? null;

  const apply = (hidden: boolean): void => {
    target.classList.toggle(opts.hiddenClass, hidden);
    if (restore) restore.hidden = !hidden;
    opts.onChange?.(hidden);
  };

  const hide = (): void => {
    if (target.classList.contains(opts.hiddenClass)) return;
    apply(true);
  };

  const show = (): void => {
    if (!target.classList.contains(opts.hiddenClass)) return;
    apply(false);
  };

  const onRestore = (): void => {
    show();
  };
  restore?.addEventListener("click", onRestore);

  return {
    hide,
    show,
    isHidden: () => target.classList.contains(opts.hiddenClass),
    dispose: () => {
      restore?.removeEventListener("click", onRestore);
    },
  };
}

function isChromeInteractiveTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  return Boolean(
    target.closest(
      "a, button, input, select, textarea, label, [role='button'], [role='menuitem'], .app-shell-topbar, .app-shell-tabbar, .chrome-restore",
    ),
  );
}

export function bindPointerMapHide(
  mapRoot: HTMLElement,
  chrome: ChromeAutoHide,
  opts?: { movePx?: number },
): () => void {
  const threshold = opts?.movePx ?? CHROME_MOVE_HIDE_PX;
  let active: { pointerId: number; x: number; y: number; moved: boolean } | null = null;

  const onDown = (event: PointerEvent): void => {
    if (event.button !== 0 && event.pointerType === "mouse") return;
    if (isChromeInteractiveTarget(event.target)) return;
    if (!mapRoot.contains(event.target as Node)) return;
    active = {
      pointerId: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      moved: false,
    };
  };

  const onMove = (event: PointerEvent): void => {
    if (!active || active.pointerId !== event.pointerId || active.moved) return;
    const dx = event.clientX - active.x;
    const dy = event.clientY - active.y;
    if (!movementExceedsHideThreshold(dx, dy, threshold)) return;
    active.moved = true;
    chrome.hide();
  };

  const onEnd = (event: PointerEvent): void => {
    if (active?.pointerId === event.pointerId) active = null;
  };

  mapRoot.addEventListener("pointerdown", onDown);
  window.addEventListener("pointermove", onMove, true);
  window.addEventListener("pointerup", onEnd, true);
  window.addEventListener("pointercancel", onEnd, true);

  return () => {
    mapRoot.removeEventListener("pointerdown", onDown);
    window.removeEventListener("pointermove", onMove, true);
    window.removeEventListener("pointerup", onEnd, true);
    window.removeEventListener("pointercancel", onEnd, true);
    active = null;
  };
}

export function bindTopEdgeReveal(
  chrome: ChromeAutoHide,
  opts?: { zonePx?: number },
): () => void {
  const zonePx = opts?.zonePx ?? CHROME_TOP_REVEAL_PX;

  const onMouseMove = (event: MouseEvent): void => {
    if (!chrome.isHidden()) return;
    if (isInTopRevealZone(event.clientY, zonePx)) chrome.show();
  };

  const onPointerDown = (event: PointerEvent): void => {
    if (!chrome.isHidden()) return;
    if (event.pointerType === "mouse") return;
    if (!isInTopRevealZone(event.clientY, zonePx)) return;
    if (isChromeInteractiveTarget(event.target)) return;
    chrome.show();
  };

  window.addEventListener("mousemove", onMouseMove, true);
  window.addEventListener("pointerdown", onPointerDown, true);

  return () => {
    window.removeEventListener("mousemove", onMouseMove, true);
    window.removeEventListener("pointerdown", onPointerDown, true);
  };
}

export function ensureChromeRestoreButton(opts?: {
  id?: string;
  label?: string;
  ariaLabel?: string;
}): HTMLButtonElement {
  const id = opts?.id ?? "btn-chrome-restore";
  let btn = document.getElementById(id) as HTMLButtonElement | null;
  if (!btn) {
    btn = document.createElement("button");
    btn.type = "button";
    btn.id = id;
    btn.className = "chrome-restore";
    btn.hidden = true;
    document.body.append(btn);
  }
  if (opts?.label != null) btn.textContent = opts.label;
  if (opts?.ariaLabel != null) btn.setAttribute("aria-label", opts.ariaLabel);
  return btn;
}
