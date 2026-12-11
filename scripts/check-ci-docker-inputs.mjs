#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const decisionSh = path.join(root, "scripts", "ci-docker-decision.sh");

function decision(pipelineFiles) {
  const env = {
    ...process.env,
    CI_PIPELINE_EVENT: "pull_request",
    CI_COMMIT_BRANCH: "cursor/ci-example",
  };
  if (pipelineFiles === undefined) {
    delete env.CI_PIPELINE_FILES;
  } else {
    env.CI_PIPELINE_FILES = pipelineFiles;
  }
  return execFileSync("sh", [decisionSh], { env, encoding: "utf8" }).trim();
}

const cases = [
  { label: "Dockerfile in array", files: '["src/a.ts","Dockerfile"]', want: "build" },
  { label: "empty array", files: "[]", want: "build" },
  { label: "unset", files: undefined, want: "build" },
  { label: "docs only", files: '["docs/README.md"]', want: "skip" },
  { label: "server-rs path", files: '["server-rs/src/x.rs"]', want: "build" },
];

const errors = [];
for (const { label, files, want } of cases) {
  let got;
  try {
    got = decision(files);
  } catch (e) {
    errors.push(`${label}: ${e.message}`);
    continue;
  }
  if (got !== want) {
    errors.push(`${label}: expected ${want}, got ${got}`);
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("ci-docker-inputs: JSON CI_PIPELINE_FILES gating ok");