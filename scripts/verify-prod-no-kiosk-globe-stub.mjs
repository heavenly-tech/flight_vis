#!/usr/bin/env node
/**
 * Ensures production frontend build does not bake VITE_E2E_SKIP_GLOBE=1 and does not
 * ship a separate kioskGlobeE2eStub chunk (stub is compile-time dead in prod).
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

const stubFiles = fs
  .readdirSync(distAssets)
  .filter((name) => name.includes("kioskGlobeE2eStub"));
if (stubFiles.length > 0) {
  fail(`unexpected stub chunks in dist: ${stubFiles.join(", ")}`);
}

for (const name of fs.readdirSync(distAssets)) {
  if (!name.endsWith(".js")) continue;
  const text = fs.readFileSync(path.join(distAssets, name), "utf8");
  if (text.includes("createKioskGlobeE2eStub")) {
    fail(`createKioskGlobeE2eStub referenced in dist/assets/${name}`);
  }
}

console.log("ok: prod dist has no kioskGlobeE2eStub chunk");