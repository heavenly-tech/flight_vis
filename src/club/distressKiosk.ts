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

function setText(el: HTMLElement, text: string): void {
  el.textContent = text;
}

function buildSoundButton(onEnableSound: () => void): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "distress-sound-btn";
  setText(btn, "Activar sonido");
  btn.addEventListener("click", () => {
    enableDistressSound();
    onEnableSound();
    playDistressBeep();
    btn.remove();
  });
  return btn;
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

      while (el.firstChild) el.removeChild(el.firstChild);

      if (active.length > 0) {
        el.classList.remove("is-calm");

        const title = document.createElement("strong");
        setText(title, "Alerta de auxilio");
        el.appendChild(title);

        const lines = document.createElement("div");
        for (const a of active) {
          const reg = (a.aircraftRegistration?.trim() || "aeronave");
          const age = formatAgeMs(now - a.lastTMs);
          const line = document.createElement("div");
          setText(line, `${reg} · última posición ${age}`);
          lines.appendChild(line);
        }
        el.appendChild(lines);

        const disclaimer = active[0]?.backupDisclaimer ?? "";
        if (disclaimer) {
          const p = document.createElement("p");
          p.className = "distress-disclaimer";
          setText(p, disclaimer);
          el.appendChild(p);
        }

        if (!distressSoundEnabled()) {
          el.appendChild(buildSoundButton(onEnableSound));
        }

        el.hidden = false;
        window.clearTimeout(clearTimer);
        return;
      }

      if (terminal.length > 0) {
        const t = terminal[0];
        const msg =
          t.status === "resolved" ? "Alerta resuelta" : "Alerta cancelada";
        el.classList.add("is-calm");
        const title = document.createElement("strong");
        setText(title, msg);
        el.appendChild(title);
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