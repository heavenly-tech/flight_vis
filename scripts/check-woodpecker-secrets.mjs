#!/usr/bin/env node
/**
 * CI and PR pipelines must not reference Woodpecker secrets (forks never receive them).
 * Workflows that use from_secret must not run on push or pull_request (use manual/cron/etc.).
 */
import fs from "node:fs";
import path from "node:path";

const PIPE_DIR = ".woodpecker";
if (!fs.existsSync(PIPE_DIR)) {
  console.log("No .woodpecker/ directory");
  process.exit(0);
}

const SECRET_MARKERS = /\bfrom_secret:\s*\S+|\bsecrets:\s*$/;

function usesSecretReference(text) {
  return SECRET_MARKERS.test(text);
}

/** True when the workflow can run on an automatic git event (push or pull_request). */
function usesAutomaticGitEvent(text) {
  if (/\bpull_request\b/.test(text)) return true;
  if (/\bevent:\s*push\b/.test(text)) return true;
  if (/\bevent:\s*\[[^\]]*\bpush\b[^\]]*\]/.test(text)) return true;
  return false;
}

const errors = [];

for (const name of fs.readdirSync(PIPE_DIR).filter((f) => /\.ya?ml$/.test(f))) {
  const file = path.join(PIPE_DIR, name);
  const text = fs.readFileSync(file, "utf8");
  if (!usesSecretReference(text)) continue;

  if (name === "ci.yml") {
    errors.push(
      `${file}: references a Woodpecker secret in the main CI pipeline. Fix: remove from_secret / secrets from all steps in ci.yml; builds and tests must run without secrets.`,
    );
    continue;
  }

  if (usesAutomaticGitEvent(text)) {
    errors.push(
      `${file}: references a Woodpecker secret but is triggered on push and/or pull_request. Fix: restrict the workflow when block to manual or cron (or another non-git event) so main/PR pushes never load it; keep secret-backed steps out of ci.yml.`,
    );
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("Woodpecker CI/PR pipelines do not reference secrets");