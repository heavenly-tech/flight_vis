#!/usr/bin/env node
import fs from "node:fs";

const WORKFLOW = ".github/workflows/ci.yml";
const scripts = JSON.parse(fs.readFileSync("package.json", "utf8")).scripts;
const ONCE = [
  ["tsc", /\btsc\b/g],
  ["vitest run", /\bvitest run\b/g],
  ["vite build", /\bvite build\b/g],
];

function expand(text, seen = new Set()) {
  return text.replace(/\bnpm (?:run )?(?:-s )?([\w:-]+)/g, (whole, name) => {
    if (name === "ci" || !(name in scripts) || seen.has(name)) return whole;
    const pre = scripts[`pre${name}`] ? `${expand(scripts[`pre${name}`], new Set([...seen, name]))} && ` : "";
    return `${pre}${expand(scripts[name], new Set([...seen, name]))}`;
  });
}

const jobs = {};
let job = null;
let inJobs = false;
for (const line of fs.readFileSync(WORKFLOW, "utf8").split("\n")) {
  if (/^jobs:\s*$/.test(line)) {
    inJobs = true;
    continue;
  }
  if (!inJobs) continue;
  const head = line.match(/^ {2}([\w-]+):\s*$/);
  if (head) {
    job = head[1];
    jobs[job] = [];
    continue;
  }
  if (job && !/^\s*-?\s*name:/.test(line)) jobs[job].push(line);
}

const errors = [];
const totals = Object.fromEntries(ONCE.map(([label]) => [label, []]));
for (const [name, lines] of Object.entries(jobs)) {
  const text = expand(lines.join("\n"));
  for (const [label, re] of ONCE) {
    const hits = text.match(re)?.length ?? 0;
    for (let i = 0; i < hits; i++) totals[label].push(name);
  }
  if (/\btest:e2e\b|playwright test/.test(lines.join("\n")) && !/FLIGHT_VIS_E2E_SERVER_BIN:/.test(lines.join("\n"))) {
    errors.push(
      `${WORKFLOW} job ${name}: runs e2e without FLIGHT_VIS_E2E_SERVER_BIN, so playwright.config.ts rebuilds the frontend and a release binary. Download the check job's e2e-dist and e2e-server artifacts and set FLIGHT_VIS_E2E_SERVER_BIN.`,
    );
  }
}
for (const [label, where] of Object.entries(totals)) {
  if (where.length > 1) {
    errors.push(
      `${WORKFLOW}: \`${label}\` runs ${where.length} times (jobs: ${where.join(", ")}) after expanding npm scripts. \`npm run build\` in the check job is the one place; call the narrower script (e.g. lint:i18n) elsewhere.`,
    );
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`CI runs ${ONCE.map(([l]) => l).join(", ")} once each; e2e reuses check artifacts`);