import fs from "node:fs";
import path from "node:path";
import { expect } from "@playwright/test";
import { installCspObservers, stubArcgisTiles } from "./globe-csp-helpers";

export { installCspObservers };

export const KIOSK_ARTIFACT_DIR = process.env.FV_KIOSK_ARTIFACT_DIR ?? "";

export async function saveKioskArtifactShot(
  page: import("@playwright/test").Page,
  filename: string,
): Promise<void> {
  if (!KIOSK_ARTIFACT_DIR) return;
  fs.mkdirSync(KIOSK_ARTIFACT_DIR, { recursive: true });
  await page.screenshot({
    path: path.join(KIOSK_ARTIFACT_DIR, filename),
    fullPage: false,
  });
}

function imageryZoomLevel(url: string): number | null {
  const m = url.match(/World_Imagery\/MapServer\/tile\/(\d+)\//);
  return m ? Number(m[1]) : null;
}

/** Refine Esri imagery before artifacts; hold 2s when `globe.tilesLoaded` is reported. */
export async function waitForKioskGlobeTilesSettled(
  page: import("@playwright/test").Page,
  options?: { holdMs?: number; timeoutMs?: number; minZoom?: number },
): Promise<{ maxImageryZoom: number | null }> {
  const holdMs = options?.holdMs ?? 2_000;
  const timeoutMs = options?.timeoutMs ?? 120_000;
  const minZoom = options?.minZoom ?? 9;

  let maxImageryZoom: number | null = null;
  const onResponse = (res: import("@playwright/test").Response) => {
    if (res.status() < 200 || res.status() >= 400) return;
    const level = imageryZoomLevel(res.url());
    if (level !== null && (maxImageryZoom === null || level > maxImageryZoom)) {
      maxImageryZoom = level;
    }
  };
  page.on("response", onResponse);

  await page.evaluate(() => window.__fvKioskGlobe?.requestRender?.());
  await page
    .waitForResponse(
      (res) => {
        const level = imageryZoomLevel(res.url());
        return level !== null && level >= minZoom && res.status() === 200;
      },
      { timeout: Math.min(timeoutMs, 90_000) },
    )
    .catch(() => undefined);

  let loadedAt: number | null = null;
  const deadline = Date.now() + Math.min(timeoutMs, 35_000);
  while (Date.now() < deadline) {
    await page.evaluate(() => window.__fvKioskGlobe?.requestRender?.());
    const loaded = await page.evaluate(() => window.__fvKioskGlobe?.getTilesLoaded?.() ?? false);
    if (loaded) {
      if (loadedAt === null) loadedAt = Date.now();
      if (Date.now() - loadedAt >= holdMs) {
        page.off("response", onResponse);
        return { maxImageryZoom };
      }
    } else {
      loadedAt = null;
    }
    await page.waitForTimeout(400);
  }

  await page.waitForTimeout(holdMs);
  page.off("response", onResponse);
  return { maxImageryZoom };
}

/** Fixed 16:9 QR placement used by kiosk artifact specs (#63 parity). */
export const KIOSK_ARTIFACT_QR_LAYOUT = {
  x: 0.76,
  y: 0.76,
  size: 0.22,
  rev: 1,
  checkinQrVisible: true,
} as const;

export async function stubKioskArtifactQrLayout(
  page: import("@playwright/test").Page,
  base: typeof KIOSK_ARTIFACT_QR_LAYOUT = KIOSK_ARTIFACT_QR_LAYOUT,
): Promise<void> {
  let layout = { ...base, drawDistanceKm: 20 as number | undefined };
  await page.route("**/api/display/kiosk-layout", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(layout),
    });
  });
  await page.route("**/api/admin/kiosk-layout", async (route) => {
    if (route.request().method() === "PATCH") {
      const body = route.request().postDataJSON() as typeof layout;
      layout = { ...layout, ...body, rev: (layout.rev ?? 1) + 1 };
      await route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify(layout),
      });
      return;
    }
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify(layout),
    });
  });
}

export async function stubKioskDisplayApis(page: import("@playwright/test").Page) {
  await page.route("**/api/club/screen/qr.svg*", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "image/svg+xml",
      body: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="#fff"/><path d="M1 1h3v3H1zm5 0h3v3H6z" fill="#111"/></svg>`,
    });
  });
}

/** Forces the kiosk 2D tile map (legacy DOM) for specs that assert tiles/markers/trails. */
export async function installForceKiosk2d(page: import("@playwright/test").Page): Promise<void> {
  await page.addInitScript(() => {
    (window as unknown as { __fvForceKiosk2d?: boolean }).__fvForceKiosk2d = true;
    const proto = HTMLCanvasElement.prototype;
    const orig = proto.getContext;
    proto.getContext = function (type: string, ...rest: unknown[]) {
      if (type === "webgl" || type === "webgl2" || type === "experimental-webgl") {
        return null;
      }
      return orig.apply(this, [type, ...rest] as never);
    };
  });
}

export async function waitForKioskMapReady(
  kioskMap: import("@playwright/test").Locator,
): Promise<"cesium" | "2d"> {
  await expect(kioskMap).toBeVisible({ timeout: 30_000 });
  let renderer = "";
  await expect
    .poll(async () => {
      renderer = (await kioskMap.getAttribute("data-map-renderer")) ?? "";
      return renderer;
    }, { timeout: 90_000 })
    .toMatch(/^(cesium|2d)$/);
  if (renderer === "cesium") {
    await expect(kioskMap.locator("canvas")).toBeVisible({ timeout: 30_000 });
  }
  return renderer as "cesium" | "2d";
}

/** Drags on the kiosk map until follow mode pauses (works for Cesium and 2D). */
export async function dragKioskMapToPauseFollow(
  page: import("@playwright/test").Page,
  kioskMap: import("@playwright/test").Locator,
  opts?: { fromX?: number; fromY?: number; deltaX?: number; deltaY?: number },
): Promise<void> {
  const mapBox = (await kioskMap.boundingBox())!;
  const fromX = mapBox.x + mapBox.width * (opts?.fromX ?? 0.5);
  const fromY = mapBox.y + mapBox.height * (opts?.fromY ?? 0.65);
  const deltaX = opts?.deltaX ?? -110;
  const deltaY = opts?.deltaY ?? 45;
  await page.mouse.move(fromX, fromY);
  await page.mouse.down();
  await page.mouse.move(fromX + deltaX, fromY + deltaY, { steps: 12 });
  await page.mouse.up();
  const pauseTimeout = process.env.CI ? 30_000 : 15_000;
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true", { timeout: pauseTimeout });
}

/** Scroll wheel on the map (reliable on SwiftShader Cesium after a recenter/flyTo). */
export async function wheelKioskMapToPauseFollow(
  page: import("@playwright/test").Page,
  kioskMap: import("@playwright/test").Locator,
): Promise<void> {
  const mapBox = (await kioskMap.boundingBox())!;
  await page.mouse.move(mapBox.x + mapBox.width * 0.5, mapBox.y + mapBox.height * 0.55);
  await page.mouse.wheel(0, 160);
  const pauseTimeout = process.env.CI ? 30_000 : 15_000;
  await expect(kioskMap).toHaveAttribute("data-follow-paused", "true", { timeout: pauseTimeout });
}

const kioskEsTextTimeout = process.env.CI ? 25_000 : 10_000;

export async function expectKioskEditVisualizationSpanish(
  page: import("@playwright/test").Page,
): Promise<void> {
  await expect(page.locator("#btn-edit-visualization")).toHaveText("Terminar edición", {
    timeout: kioskEsTextTimeout,
  });
  await expect(page.locator("#kiosk-edit-visualization-panel-title")).toHaveText(
    "Editar visualización",
    { timeout: kioskEsTextTimeout },
  );
}

export async function expectQrImageFillsWrap(
  qrWrap: import("@playwright/test").Locator,
): Promise<void> {
  await expect
    .poll(
      async () =>
        qrWrap.evaluate((wrap) => {
          const img = wrap.querySelector("img");
          if (!img) return null;
          const style = getComputedStyle(wrap);
          const padX =
            Number.parseFloat(style.paddingLeft) + Number.parseFloat(style.paddingRight);
          const contentW = wrap.clientWidth - padX;
          const imgW = img.getBoundingClientRect().width;
          return { contentW, imgW };
        }),
      { timeout: 10_000 },
    )
    .not.toBeNull();
  const metrics = await qrWrap.evaluate((wrap) => {
    const img = wrap.querySelector("img")!;
    const style = getComputedStyle(wrap);
    const padX = Number.parseFloat(style.paddingLeft) + Number.parseFloat(style.paddingRight);
    return {
      contentW: wrap.clientWidth - padX,
      imgW: img.getBoundingClientRect().width,
    };
  });
  expect(Math.abs(metrics.imgW - metrics.contentW)).toBeLessThan(3);
}

export async function loginDemoAdmin(page: import("@playwright/test").Page) {
  await page.addInitScript(() => {
    localStorage.setItem("fv_locale", "es");
  });
  await page.route("**/api/club/i18n/context", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({
        userLocale: "es",
        clubDefaultLocale: "es",
        resolvedLocale: "es",
      }),
    });
  });
  const login = await page.request.post("/api/club/login", {
    data: { email: "admin@demo.test", password: "password12" },
  });
  expect(login.ok()).toBeTruthy();
}

export async function stubKioskMapAndBase(
  page: import("@playwright/test").Page,
  aircraft: unknown[] = [],
) {
  await stubArcgisTiles(page);
  await stubKioskDisplayApis(page);
  await page.route("**/api/display/map", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ aircraft }),
    });
  });
  await page.route("**/api/display/base", async (route) => {
    await route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ icao: "SCTB", lat: -33.456, lon: -70.548, clubName: "Club demo" }),
    });
  });
}