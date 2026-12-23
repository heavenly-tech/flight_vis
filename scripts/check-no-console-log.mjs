#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import fs from "node:fs";

const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
  .split("\0")
  .filter(Boolean);

function isAppSource(file) {
  if (file.startsWith("src/") && /\.(ts|tsx|js|mjs|css)$/.test(file)) return true;
  if (file.startsWith("public/") && /\.(js|mjs)$/.test(file)) return true;
  if (/\.html$/.test(file) && !file.startsWith("e2e/")) return true;
  return false;
}

const LOG_CALL = /(?<![\w$])console\s*\.\s*log\s*(?:\.\s*bind\s*)?\(/;

const errors = [];

for (const file of tracked) {
  if (!isAppSource(file)) continue;
  if (!fs.existsSync(file)) continue;
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) continue;
  const text = buf.toString("utf8");
  text.split("\n").forEach((line, i) => {
    const code = line.replace(/\/\/.*$/, "");
    if (LOG_CALL.test(code)) {
      errors.push(
        `${file}:${i + 1}: console.log is not allowed in app code. Fix: delete the call (prefer no debug logging in committed UI); use console.error or console.warn only for real failures users or operators must see.`,
      );
    }
  });
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("no console.log in app sources");
