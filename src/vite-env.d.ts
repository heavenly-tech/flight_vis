/// <reference types="vite/client" />

declare const CESIUM_BASE_URL: string;
/** True only when built with VITE_E2E_SKIP_GLOBE=1 (Playwright dev-ui). */
declare const __FV_KIOSK_E2E_STUB__: boolean;

interface ImportMetaEnv {
  readonly VITE_CESIUM_ION_TOKEN?: string;
  /** Set to `1` with a token to use Cesium ion terrain (not prod CSP default). */
  readonly VITE_USE_CESIUM_ION_TERRAIN?: string;
  readonly VITE_E2E_SKIP_GLOBE?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
