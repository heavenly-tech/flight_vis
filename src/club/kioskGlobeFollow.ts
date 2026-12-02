import { KIOSK_GLOBE_FOLLOW_IDLE_MS } from "./kioskGlobeLogic";

export type KioskGlobeFollowOptions = {
  followIdleMs?: number;
  onFollowPausedChange?: (paused: boolean) => void;
  onIdleResume?: () => void;
};

export type KioskGlobeFollowController = {
  isFollowPaused: () => boolean;
  pauseFollow: () => void;
  resumeFollow: () => void;
  noteInteraction: () => void;
  attach: (container: HTMLElement) => void;
  detach: () => void;
  setFollowIdleMs: (ms: number) => void;
};

export function createKioskGlobeFollowController(
  opts: KioskGlobeFollowOptions = {},
): KioskGlobeFollowController {
  let followPaused = false;
  let container: HTMLElement | null = null;
  let idleTimer: number | undefined;
  let followIdleMs = opts.followIdleMs ?? KIOSK_GLOBE_FOLLOW_IDLE_MS;

  const syncPaused = () => {
    container?.setAttribute("data-follow-paused", followPaused ? "true" : "false");
    container?.setAttribute("data-user-view", followPaused ? "true" : "false");
    opts.onFollowPausedChange?.(followPaused);
  };

  const clearIdleTimer = () => {
    window.clearTimeout(idleTimer);
    idleTimer = undefined;
  };

  const scheduleIdleResume = () => {
    clearIdleTimer();
    if (!followPaused) return;
    idleTimer = window.setTimeout(() => {
      resumeFollow();
    }, followIdleMs);
  };

  const pauseFollow = () => {
    if (!followPaused) {
      followPaused = true;
      syncPaused();
    }
    scheduleIdleResume();
  };

  const resumeFollow = () => {
    clearIdleTimer();
    const wasPaused = followPaused;
    followPaused = false;
    syncPaused();
    if (wasPaused) {
      opts.onIdleResume?.();
    }
  };

  const attach = (el: HTMLElement) => {
    detach();
    container = el;
    syncPaused();
  };

  const detach = () => {
    clearIdleTimer();
    container = null;
  };

  return {
    isFollowPaused: () => followPaused,
    pauseFollow,
    resumeFollow,
    noteInteraction: () => {
      if (followPaused) scheduleIdleResume();
    },
    attach,
    detach,
    setFollowIdleMs: (ms: number) => {
      followIdleMs = ms;
      if (followPaused) scheduleIdleResume();
    },
  };
}