#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";

const errors = [];
const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" })
  .split("\0")
  .filter(Boolean);

const gha = tracked.filter((f) => /^\.github\/workflows\/.+\.ya?ml$/.test(f));
for (const file of gha) {
  errors.push(
    `${file}: GitHub Actions workflow is not used. Fix: delete it; CI lives under .woodpecker/ (see docs/ARCHITECTURE.md).`,
  );
}

if (!fs.existsSync(".woodpecker/ci.yml")) {
  errors.push(".woodpecker/ci.yml: missing primary Woodpecker pipeline");
}

const DOC_GLOBS = [
  /^AGENTS\.md$/,
  /^\.agents\/.*\.md$/,
  /^docs\/(CI|ARCHITECTURE|SPEC)\.md$/,
];
const BAD_CI_CLAIM =
  /\bGitHub Actions\b|\.github\/workflows\b|github\.com\/.*\/actions/i;

for (const file of tracked) {
  if (!DOC_GLOBS.some((re) => re.test(file))) continue;
  if (!fs.existsSync(file)) continue;
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) continue;
  buf
    .toString("utf8")
    .split("\n")
    .forEach((line, i) => {
      if (!BAD_CI_CLAIM.test(line)) return;
      if (/not\s+GitHub Actions|not\s+\.github\/workflows|Woodpecker/i.test(line)) return;
      errors.push(
        `${file}:${i + 1}: agent/CI docs must not claim GitHub Actions. Fix: point at .woodpecker/ only.`,
      );
    });
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("woodpecker-only CI ok");
