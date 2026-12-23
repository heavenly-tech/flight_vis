import { afterEach, describe, expect, it, vi } from "vitest";
import {
  GLOBE_LOADING_WATCHDOG_MS,
  installGlobeBootFailureListeners,
  isGlobeSignedIn,
  loadGlobeAuthSession,
  resolveGlobeLoadingWatchdogMs,
  showGlobeBootFailure,
  startGlobeLoadingWatchdog,
} from "./bootResilience";

describe("globe boot resilience", () => {
  afterEach(() => {
    vi.useRealTimers();
    delete window.__fvGlobeLoadingWatchdogMs;
    document.body.innerHTML = "";
  });

  it("treats session.loggedIn or auth.authenticated as signed in", () => {
    expect(isGlobeSignedIn({ loggedIn: false }, { authenticated: false })).toBe(false);
    expect(isGlobeSignedIn({ loggedIn: true }, { authenticated: false })).toBe(true);
    expect(isGlobeSignedIn({ loggedIn: false }, { authenticated: true })).toBe(true);
  });

  it("honors an e2e watchdog override", () => {
    expect(resolveGlobeLoadingWatchdogMs()).toBe(GLOBE_LOADING_WATCHDOG_MS);
    window.__fvGlobeLoadingWatchdogMs = 250;
    expect(resolveGlobeLoadingWatchdogMs()).toBe(250);
  });

  it("fires the loading watchdog only while loading remains visible", () => {
    vi.useFakeTimers();
    let loading = true;
    const onStall = vi.fn();
    const watchdog = startGlobeLoadingWatchdog({
      ms: 1_000,
      isLoading: () => loading,
      onStall,
    });
    vi.advanceTimersByTime(999);
    expect(onStall).not.toHaveBeenCalled();
    loading = false;
    vi.advanceTimersByTime(2);
    expect(onStall).not.toHaveBeenCalled();
    watchdog.clear();

    loading = true;
    const active = startGlobeLoadingWatchdog({
      ms: 500,
      isLoading: () => loading,
      onStall,
    });
    vi.advanceTimersByTime(500);
    expect(onStall).toHaveBeenCalledTimes(1);
    active.clear();
  });

  it("clears the loading overlay and wires Reload on boot failure", () => {
    document.body.innerHTML = `
      <div id="error" hidden>
        <p id="msg"></p>
        <button type="button" id="reload"></button>
      </div>
    `;
    const setGlobeLoading = vi.fn();
    const reload = vi.fn();
    const original = window.location;
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { ...original, reload },
    });

    showGlobeBootFailure({
      kind: "error",
      message: "Could not start",
      reloadLabel: "Reload",
      setGlobeLoading,
      errorRoot: document.querySelector("#error")!,
      messageEl: document.querySelector("#msg")!,
      reloadBtn: document.querySelector("#reload")!,
    });

    expect(setGlobeLoading).toHaveBeenCalledWith(false);
    expect(document.querySelector("#error")!.hidden).toBe(false);
    expect(document.querySelector("#msg")!.textContent).toBe("Could not start");
    expect(document.querySelector("#reload")!.textContent).toBe("Reload");
    document.querySelector<HTMLButtonElement>("#reload")!.click();
    expect(reload).toHaveBeenCalled();

    Object.defineProperty(window, "location", {
      configurable: true,
      value: original,
    });
  });

  it("installs unhandledrejection and error listeners gated by shouldHandle", () => {
    const onFailure = vi.fn();
    let handle = true;
    const remove = installGlobeBootFailureListeners({
      shouldHandle: () => handle,
      onFailure,
    });
    const rejection = new Event("unhandledrejection") as PromiseRejectionEvent;
    Object.defineProperty(rejection, "reason", { value: "boom" });
    window.dispatchEvent(rejection);
    expect(onFailure).toHaveBeenCalledWith("error", "boom");
    handle = false;
    onFailure.mockClear();
    window.dispatchEvent(new ErrorEvent("error", { message: "late", error: new Error("late") }));
    expect(onFailure).not.toHaveBeenCalled();
    remove();
  });

  it("loads auth and account/club session in one helper", async () => {
    const getAuth = vi.fn(async () => ({
      authenticated: false,
      configured: true,
      canManageLibrary: false,
    }));
    const fetchImpl = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/account/me")) {
        return new Response("{}", { status: 200 });
      }
      if (url.includes("/api/club/me")) {
        return new Response(JSON.stringify({ pilot: { role: "admin" } }), { status: 200 });
      }
      return new Response("{}", { status: 404 });
    });

    const result = await loadGlobeAuthSession({ getAuth, fetchImpl });
    expect(result.auth.authenticated).toBe(false);
    expect(result.session).toEqual({ loggedIn: true, clubAdmin: true });
    expect(getAuth).toHaveBeenCalled();
  });
});
