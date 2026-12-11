#!/usr/bin/env node
/**
 * CI and PR pipelines must not reference Woodpecker secrets (forks never receive them).
 * Only default-branch publish/deploy workflows may use from_secret.
 */
import fs from "node:fs";
import path from "node:path";

const PIPE_DIR = ".woodpecker";
if (!fs.existsSync(PIPE_DIR)) {
  console.log("No .woodpecker/ directory");
  process.exit(0);
}

const SECRET_MARKERS = /\bfrom_secret:\s*\S+|\bsecrets:\s*$/;

function usesPullRequestTrigger(text) {
  return /pull_request/.test(text);
}

function usesSecretReference(text) {
  return SECRET_MARKERS.test(text);
}

const errors = [];

for (const name of fs.readdirSync(PIPE_DIR).filter((f) => /\.ya?ml$/.test(f))) {
  const file = path.join(PIPE_DIR, name);
  const text = fs.readFileSync(file, "utf8");
  if (!usesSecretReference(text)) continue;

  if (name === "ci.yml") {
    const prTrigger = usesPullRequestTrigger(text);
    const hasPrSafeIonStep =
      prTrigger &&
      /name:\s*kiosk-artifacts-ion\b/.test(text) &&
      /kiosk-artifacts-ion[\s\S]*?when:[\s\S]*?branch:\s*main/.test(text);
    if (!hasPrSafeIonStep) {
      errors.push(
        `${file}: references a Woodpecker secret in the main CI pipeline. Fix: confine ion secrets to a main/manual-only step (kiosk-artifacts-ion) or remove from_secret.`,
      );
    }
    continue;
  }

  if (usesPullRequestTrigger(text)) {
    errors.push(
      `${file}: references a Woodpecker secret but runs on pull_request. Fix: remove from_secret from build/test/lint/e2e steps; use a separate workflow that only runs on push to the default branch for steps that truly need secrets.`,
    );
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("Woodpecker CI/PR pipelines do not reference secrets");