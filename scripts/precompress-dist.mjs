/**
 * Writes `.br` / `.gz` sidecars next to compressible files under `dist/`
 * for static serving (`server-rs/src/static_files.rs`).
 */
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const distDir = path.join(root, "dist");
const compressibleExt = new Set([
  ".css",
  ".gpx",
  ".html",
  ".js",
  ".json",
  ".map",
  ".mjs",
  ".svg",
  ".txt",
  ".wasm",
  ".xml",
]);
const minBytes = 256;

function walk(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(full, out);
      continue;
    }
    if (!entry.isFile()) continue;
    if (entry.name.endsWith(".br") || entry.name.endsWith(".gz")) continue;
    out.push(full);
  }
  return out;
}

function shouldCompress(filePath) {
  const rel = path.relative(distDir, filePath).split(path.sep).join("/");
  if (rel.startsWith("geoid/")) return true;
  const ext = path.extname(filePath).toLowerCase();
  return compressibleExt.has(ext);
}

function writeSidecars(filePath, bytes) {
  const gzPath = `${filePath}.gz`;
  const brPath = `${filePath}.br`;
  if (!fs.existsSync(gzPath)) {
    fs.writeFileSync(gzPath, zlib.gzipSync(bytes, { level: 9 }));
  }
  if (!fs.existsSync(brPath)) {
    fs.writeFileSync(
      brPath,
      zlib.brotliCompressSync(bytes, {
        params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 },
      }),
    );
  }
}

if (!fs.existsSync(distDir)) {
  console.error(`precompress-dist: missing ${distDir}`);
  process.exit(1);
}

let count = 0;
for (const filePath of walk(distDir)) {
  if (!shouldCompress(filePath)) continue;
  const bytes = fs.readFileSync(filePath);
  if (bytes.length < minBytes && !path.relative(distDir, filePath).startsWith(`geoid${path.sep}`)) {
    continue;
  }
  writeSidecars(filePath, bytes);
  count += 1;
}

console.log(`precompress-dist: sidecars for ${count} file(s) under dist/`);
