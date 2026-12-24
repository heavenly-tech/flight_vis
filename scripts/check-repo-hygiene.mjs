#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";

const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
  .split("\0")
  .filter((f) => f && fs.existsSync(f));
const errors = [];

const RUST_DIRS = /^server-rs\/(src|tests|benches|examples)\//;
for (const file of tracked) {
  if (/\.rs(\.snippet)?$/.test(file) && !RUST_DIRS.test(file) && file !== "server-rs/build.rs") {
    errors.push(
      `${file}: Rust source outside server-rs/{src,tests,benches,examples} is never compiled. Move it into the crate or delete it.`,
    );
  }
}

const SELF = "scripts/check-repo-hygiene.mjs";
const MACHINE_PATH = "/opt/" + "cursor";
for (const file of tracked) {
  if (file === SELF) continue;
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) continue;
  buf
    .toString("utf8")
    .split("\n")
    .forEach((line, i) => {
      if (line.includes(MACHINE_PATH)) {
        errors.push(
          `${file}:${i + 1}: hardcoded ${MACHINE_PATH} path. Read FV_KIOSK_ARTIFACT_DIR / SCREENSHOT_DIR / FV_ARTIFACT_DIR, or default to the gitignored artifacts/ dir.`,
        );
      }
    });
}

const scripts = JSON.parse(fs.readFileSync("package.json", "utf8")).scripts;
const docs = tracked.filter((f) => f === "AGENTS.md" || /^\.agents\/.*\.md$/.test(f));
for (const file of docs) {
  fs.readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      const m = line.match(/^\s*(?:npm|bun) run ([\w:-]+)\s+#\s*(.+?)\s*$/);
      if (!m) return;
      const [, name, comment] = m;
      if (!comment.includes("&&")) return;
      if (scripts[name] !== comment) {
        errors.push(
          `${file}:${i + 1}: comment for \`bun run ${name}\` says "${comment}" but package.json runs "${scripts[name]}". Copy package.json scripts.${name} or drop the comment.`,
        );
      }
    });
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`repo hygiene ok (${tracked.length} tracked files)`);