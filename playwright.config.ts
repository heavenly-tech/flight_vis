import { defineConfig } from "@playwright/test";

const databaseUrl =
  process.env.DATABASE_URL ??
  "postgres://postgres:postgres@127.0.0.1:5432/flight_vis_test";

const e2eApiPort = process.env.PORT ?? process.env.FLIGHT_VIS_E2E_API_PORT ?? "8080";
const e2eCspPort = process.env.E2E_CSP_PORT ?? "19090";

const apiEnv = {
  ...process.env,
  DATABASE_URL: databaseUrl,
  FLIGHT_CLUB_SLUG: "demo",
  FLIGHT_CLUB_SEED_DEMO: "1",
  PORT: e2eApiPort,
};

const apiReleaseBinary = "server-rs/target/release/flight_vis";
const apiWebServerCommand = process.env.CI
  ? apiReleaseBinary
  : "npm run prebuild && npx tsc --noEmit && npx vite build && cargo +1.98.0 run --release --manifest-path server-rs/Cargo.toml";

const swiftShaderArgs = [
  "--use-gl=angle",
  "--use-angle=swiftshader",
  "--enable-unsafe-swiftshader",
  "--ignore-gpu-blocklist",
];

export default defineConfig({
  testDir: "e2e",
  timeout: 60_000,
  use: {
    launchOptions: {
      args: swiftShaderArgs,
    },
  },
  projects: [
    {
      name: "dev-ui",
      testIgnore: [
        /csp-prod\.spec\.ts/,
        /globe-csp\.spec\.ts/,
        /auth-csp\.spec\.ts/,
        /embed-3d\.spec\.ts/,
        /admin-checkin-qr\.spec\.ts/,
        /kiosk-cesium-artifacts\.spec\.ts/,
        /kiosk-real-tiles-artifacts\.spec\.ts/,
        /kiosk-terrain-artifacts\.spec\.ts/,
        /kiosk-draw-limit-tile-benchmark\.spec\.ts/,
      ],
      use: {
        baseURL: "http://127.0.0.1:5173",
        locale: "es-CL",
        timezoneId: "America/Santiago",
        extraHTTPHeaders: {
          "Accept-Language": "es-CL,es;q=0.9",
        },
      },
    },
    {
      name: "prod-csp",
      testMatch: /csp-prod\.spec\.ts/,
      timeout: 120_000,
      use: {
        baseURL: `http://127.0.0.1:${e2eApiPort}`,
      },
    },
    {
      name: "globe-csp",
      testMatch: /(globe-csp|auth-csp|embed-3d)\.spec\.ts/,
      fullyParallel: false,
      workers: 1,
      timeout: 120_000,
      use: {
        baseURL: `http://127.0.0.1:${e2eCspPort}`,
      },
    },
    {
      name: "admin-checkin-qr",
      testMatch: /admin-checkin-qr\.spec\.ts/,
      fullyParallel: false,
      workers: 1,
      use: {
        baseURL: "http://127.0.0.1:5173",
      },
    },
  ],
  webServer: [
    {
      command: apiWebServerCommand,
      url: `http://127.0.0.1:${e2eApiPort}/api/health`,
      env: apiEnv,
      timeout: 300_000,
      reuseExistingServer: !process.env.CI,
    },
    {
      command: "npx --yes wait-on dist/index.html && node scripts/e2e-csp-gateway.mjs",
      url: `http://127.0.0.1:${e2eCspPort}/`,
      env: {
        ...process.env,
        E2E_CSP_PORT: e2eCspPort,
        FLIGHT_VIS_API_ORIGIN: `http://127.0.0.1:${e2eApiPort}`,
      },
      timeout: 120_000,
      reuseExistingServer: !process.env.CI,
    },
    {
      command:
        "npx --yes wait-on dist/index.html && npm run preview -- --host 127.0.0.1 --port 5173",
      url: "http://127.0.0.1:5173",
      env: {
        ...process.env,
        PORT: e2eApiPort,
      },
      timeout: 180_000,
      reuseExistingServer: !process.env.CI,
    },
  ],
});