#!/usr/bin/env node
/**
 * Ensures production build does not bake VITE_E2E_SKIP_GLOBE and does not use the
 * removed compile-time kiosk stub flag. The lazy kioskGlobeE2eStub chunk may exist
 * but is only loaded when tests set ?kioskGlobeStub=1 or window.__fvKioskGlobeStub.
 */
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const distAssets = path.join(root, "dist", "assets");

function fail(msg) {
  console.error(`verify-prod-no-kiosk-globe-stub: ${msg}`);
  process.exit(1);
}

if (!fs.existsSync(distAssets)) {
  fail("dist/assets missing; run npm run build first");
}

for (const name of fs.readdirSync(distAssets)) {
  if (!name.endsWith(".js")) continue;
  const text = fs.readFileSync(path.join(distAssets, name), "utf8");
  if (text.includes('VITE_E2E_SKIP_GLOBE":"1"') || text.includes("VITE_E2E_SKIP_GLOBE=1")) {
    fail(`VITE_E2E_SKIP_GLOBE=1 baked into dist/assets/${name}`);
  }
  if (text.includes("__FV_KIOSK_E2E_STUB__")) {
    fail(`__FV_KIOSK_E2E_STUB__ still present in dist/assets/${name}`);
  }
}

console.log("ok: prod dist has no compile-time kiosk globe stub flag");