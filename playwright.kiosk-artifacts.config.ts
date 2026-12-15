/**
 * Isolated Playwright config for real WebGL Cesium kiosk screenshots.
 * Does NOT set VITE_E2E_SKIP_GLOBE (prod-like dist).
 */
import { defineConfig } from "@playwright/test";

const databaseUrl =
  process.env.DATABASE_URL ??
  "postgres://postgres:postgres@127.0.0.1:5432/flight_vis_test";

const apiPort = process.env.PORT ?? "8080";
const previewPort = "5174";

const apiEnv = {
  ...process.env,
  DATABASE_URL: databaseUrl,
  FLIGHT_CLUB_SLUG: "demo",
  FLIGHT_CLUB_SEED_DEMO: "1",
  PORT: apiPort,
};

export default defineConfig({
  testDir: "e2e",
  timeout: 120_000,
  // Parallel workers across independent screenshot tests/projects (shared API is read-mostly).
  fullyParallel: true,
  workers: 4,
  projects: [
    {
      name: "kiosk-cesium-artifacts",
      testMatch: /kiosk-cesium-artifacts\.spec\.ts/,
      use: {
        baseURL: `http://127.0.0.1:${previewPort}`,
        launchOptions: {
          args: [
            "--use-gl=angle",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--ignore-gpu-blocklist",
          ],
        },
      },
    },
    {
      name: "kiosk-terrain-artifacts",
      testMatch: /kiosk-terrain-artifacts\.spec\.ts/,
      use: {
        baseURL: `http://127.0.0.1:${apiPort}`,
        launchOptions: {
          args: [
            "--use-gl=angle",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--ignore-gpu-blocklist",
          ],
        },
      },
    },
    {
      name: "kiosk-draw-tile-benchmark",
      testMatch: /kiosk-draw-limit-tile-benchmark\.spec\.ts/,
      timeout: 600_000,
      use: {
        baseURL: `http://127.0.0.1:${apiPort}`,
        launchOptions: {
          args: [
            "--use-gl=angle",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--ignore-gpu-blocklist",
          ],
        },
      },
    },
    {
      name: "kiosk-real-tiles",
      testMatch: /kiosk-real-tiles-artifacts\.spec\.ts/,
      use: {
        baseURL: `http://127.0.0.1:${apiPort}`,
        launchOptions: {
          args: [
            "--use-gl=angle",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--ignore-gpu-blocklist",
          ],
        },
      },
    },
  ],
  webServer: [
    {
      command: "bash scripts/start-kiosk-artifact-servers.sh",
      url: `http://127.0.0.1:${previewPort}`,
      timeout: 600_000,
      env: apiEnv,
      reuseExistingServer: false,
    },
  ],
});