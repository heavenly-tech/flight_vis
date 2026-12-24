#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";

const PIPE_DIR = ".woodpecker";
const scripts = JSON.parse(fs.readFileSync("package.json", "utf8")).scripts;
const ONCE = [
  ["tsc", /\btsc\b/g],
  ["vitest run", /\bvitest run\b/g],
  ["vite build", /\bvite build\b/g],
];

function expand(text, seen = new Set()) {
  return text.replace(/\b(?:npm|bun) (?:run )?(?:-s )?([\w:-]+)/g, (whole, name) => {
    if (name === "ci" || !(name in scripts) || seen.has(name)) return whole;
    const pre = scripts[`pre${name}`] ? `${expand(scripts[`pre${name}`], new Set([...seen, name]))} && ` : "";
    return `${pre}${expand(scripts[name], new Set([...seen, name]))}`;
  });
}

const pipelineFiles = fs.existsSync(PIPE_DIR)
  ? fs.readdirSync(PIPE_DIR).filter((f) => /\.ya?ml$/.test(f)).map((f) => path.join(PIPE_DIR, f))
  : [];
const ONCE_FILE = path.join(PIPE_DIR, "ci.yml");

const errors = [];
const totals = Object.fromEntries(ONCE.map(([label]) => [label, []]));

if (fs.existsSync(ONCE_FILE)) {
  const allText = expand(fs.readFileSync(ONCE_FILE, "utf8"));
  for (const [label, re] of ONCE) {
    const hits = allText.match(re)?.length ?? 0;
    for (let i = 0; i < hits; i++) totals[label].push(ONCE_FILE);
  }
}

for (const file of pipelineFiles) {
  const lines = fs.readFileSync(file, "utf8").split("\n");
  const e2eText = lines.join("\n");
  if (/\btest:e2e\b|playwright test/.test(e2eText) && !/FLIGHT_VIS_E2E_SERVER_BIN/.test(e2eText)) {
    errors.push(
      `${file}: runs e2e without FLIGHT_VIS_E2E_SERVER_BIN, so Playwright rebuilds the API. Build server-rs/target/release/flight_vis in the rust step and pass it through.`,
    );
  }
}

if (fs.existsSync(ONCE_FILE)) {
  const ci = fs.readFileSync(ONCE_FILE, "utf8");
  const dockerBlock = ci.split(/\n  - name: /).find((b) => b.startsWith("docker-image"));
  if (!dockerBlock) {
    errors.push(`${ONCE_FILE}: missing docker-image step`);
  } else if (!/flight_vis-ci-cache:\/cache/.test(dockerBlock)) {
    errors.push(
      `${ONCE_FILE}: docker-image must mount flight_vis-ci-cache:/cache so the shared volume stays attached between release-build and e2e. Fix: add that volume next to docker.sock.`,
    );
  }
}

for (const [label, where] of Object.entries(totals)) {
  if (where.length > 1) {
    errors.push(
      `${PIPE_DIR}: \`${label}\` runs ${where.length} times (${where.join(", ")}) after expanding bun scripts. Run \`bun run build\` once in the check pipeline.`,
    );
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`Woodpecker runs ${ONCE.map(([l]) => l).join(", ")} once each; e2e reuses the release binary`);
