import "./distressKiosk.css";

export type DistressAlertFeed = {
  alertId: string;
  status: string;
  aircraftRegistration?: string | null;
  lastTMs: number;
  lastLat: number;
  lastLon: number;
  backupDisclaimer: string;
};

const SOUND_KEY = "fv_distress_sound";

export function distressSoundEnabled(): boolean {
  try {
    return localStorage.getItem(SOUND_KEY) === "1";
  } catch {
    return false;
  }
}

export function enableDistressSound(): void {
  try {
    localStorage.setItem(SOUND_KEY, "1");
  } catch {
    /* ignore */
  }
}

let beepCtx: AudioContext | null = null;

export function playDistressBeep(): void {
  if (!distressSoundEnabled()) return;
  try {
    beepCtx ??= new AudioContext();
    const ctx = beepCtx;
    const o = ctx.createOscillator();
    const g = ctx.createGain();
    o.type = "sine";
    o.frequency.value = 880;
    g.gain.value = 0.08;
    o.connect(g);
    g.connect(ctx.destination);
    o.start();
    o.stop(ctx.currentTime + 0.15);
  } catch {
    /* autoplay blocked */
  }
}

function formatAgeMs(ageMs: number): string {
  const sec = Math.max(0, Math.floor(ageMs / 1000));
  if (sec < 60) return `hace ${sec} s`;
  const min = Math.floor(sec / 60);
  return `hace ${min} min`;
}

export type DistressKioskUi = {
  mount: (parent: HTMLElement) => void;
  update: (alerts: DistressAlertFeed[]) => void;
  focusNewest: (alerts: DistressAlertFeed[]) => string | null;
};

export function createDistressKioskUi(onEnableSound: () => void): DistressKioskUi {
  let banner: HTMLDivElement | null = null;
  let parentEl: HTMLElement | null = null;
  let lastStatuses = new Map<string, string>();
  let clearTimer: number | undefined;

  function ensureBanner(): HTMLDivElement {
    if (banner && parentEl) return banner;
    banner = document.createElement("div");
    banner.className = "distress-kiosk-banner";
    banner.hidden = true;
    banner.setAttribute("role", "alert");
    parentEl?.prepend(banner);
    return banner;
  }

  return {
    mount(parent) {
      parentEl = parent;
      ensureBanner();
    },
    focusNewest(alerts) {
      const active = alerts.filter((a) => a.status === "active");
      if (active.length === 0) return null;
      active.sort((a, b) => b.lastTMs - a.lastTMs);
      return active[0]?.alertId ?? null;
    },
    update(alerts) {
      const el = ensureBanner();
      const now = Date.now();
      const active = alerts.filter((a) => a.status === "active");
      const terminal = alerts.filter((a) => a.status === "cancelled" || a.status === "resolved");

      for (const a of active) {
        const prev = lastStatuses.get(a.alertId);
        if (prev !== "active" && prev !== undefined) {
          playDistressBeep();
        } else if (!prev) {
          playDistressBeep();
        }
        lastStatuses.set(a.alertId, a.status);
      }

      if (active.length > 0) {
        el.classList.remove("is-calm");
        const lines = active.map((a) => {
          const reg = a.aircraftRegistration?.trim() || "aeronave";
          const age = formatAgeMs(now - a.lastTMs);
          return `${reg} · última posición ${age}`;
        });
        const disclaimer = active[0]?.backupDisclaimer ?? "";
        const soundBtn =
          distressSoundEnabled()
            ? ""
            : `<button type="button" class="distress-sound-btn" data-distress-sound>Activar sonido</button>`;
        el.innerHTML = `<strong>Alerta de auxilio</strong><div>${lines.join("<br>")}</div><p class="distress-disclaimer">${disclaimer}</p>${soundBtn}`;
        const btn = el.querySelector<HTMLButtonElement>("[data-distress-sound]");
        btn?.addEventListener("click", () => {
          enableDistressSound();
          onEnableSound();
          playDistressBeep();
          btn.remove();
        });
        el.hidden = false;
        window.clearTimeout(clearTimer);
        return;
      }

      if (terminal.length > 0) {
        const t = terminal[0];
        const msg =
          t.status === "resolved" ? "Alerta resuelta" : "Alerta cancelada";
        el.classList.add("is-calm");
        el.innerHTML = `<strong>${msg}</strong>`;
        el.hidden = false;
        window.clearTimeout(clearTimer);
        clearTimer = window.setTimeout(() => {
          el.hidden = true;
        }, 8000);
        return;
      }

      el.hidden = true;
    },
  };
}