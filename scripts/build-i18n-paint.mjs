#!/usr/bin/env node
/**
 * Bundle synchronous locale paint for strict CSP (classic script, no type=module).
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { build } = require("esbuild");

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const entry = path.join(root, "src/i18n/paintSyncIife.ts");
const outDir = path.join(root, "public");
const outfile = path.join(outDir, "i18n-paint.js");

export async function buildI18nPaint() {
  fs.mkdirSync(outDir, { recursive: true });
  await build({
    entryPoints: [entry],
    bundle: true,
    format: "iife",
    platform: "browser",
    target: "es2020",
    outfile,
    logLevel: "info",
    minify: process.env.NODE_ENV === "production",
  });
  const stat = fs.statSync(outfile);
  if (!stat.size) throw new Error("i18n-paint.js is empty");
}

const isMain =
  process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  await buildI18nPaint();
  const { size } = fs.statSync(outfile);
  console.log(`Wrote ${outfile} (${size} bytes)`);
}