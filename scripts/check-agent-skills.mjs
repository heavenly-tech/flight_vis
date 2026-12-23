#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";

const SKILLS_ROOT = ".agents/skills";
const AGENTS = "AGENTS.md";
const errors = [];

if (!fs.existsSync(SKILLS_ROOT)) {
  console.error(`${SKILLS_ROOT}: missing skills directory`);
  process.exit(1);
}

const skillDirs = fs
  .readdirSync(SKILLS_ROOT, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name)
  .sort();

const skillPaths = [];
for (const name of skillDirs) {
  const rel = path.join(SKILLS_ROOT, name, "SKILL.md");
  skillPaths.push(rel);
  if (!fs.existsSync(rel)) {
    errors.push(`${rel}: missing SKILL.md for skill "${name}"`);
    continue;
  }
  const text = fs.readFileSync(rel, "utf8");
  if (!text.startsWith("---\n")) {
    errors.push(`${rel}: missing YAML frontmatter (--- … ---)`);
    continue;
  }
  const end = text.indexOf("\n---\n", 4);
  if (end < 0) {
    errors.push(`${rel}: unclosed YAML frontmatter`);
    continue;
  }
  const fm = text.slice(4, end);
  if (!/^name:\s*\S+/m.test(fm)) {
    errors.push(`${rel}: frontmatter needs name:`);
  }
  if (!/^description:\s*\S+/m.test(fm)) {
    errors.push(`${rel}: frontmatter needs description:`);
  }
  const declared = fm.match(/^name:\s*(\S+)/m)?.[1];
  if (declared && declared !== name) {
    errors.push(`${rel}: frontmatter name "${declared}" must equal directory "${name}"`);
  }
}

if (!fs.existsSync(AGENTS)) {
  errors.push(`${AGENTS}: missing always-on agent guide`);
} else {
  const agents = fs.readFileSync(AGENTS, "utf8");
  for (const rel of skillPaths) {
    if (!agents.includes(rel) && !agents.includes(rel.replaceAll("\\", "/"))) {
      errors.push(
        `${AGENTS}: must list \`${rel}\` so agents load the skill. Fix: add a bullet under the skills list.`,
      );
    }
  }
  const listed = [...agents.matchAll(/\.agents\/skills\/([a-z0-9-]+)\/SKILL\.md/g)].map(
    (m) => m[1],
  );
  for (const name of listed) {
    if (!skillDirs.includes(name)) {
      errors.push(
        `${AGENTS}: lists missing skill "${name}". Fix: remove the bullet or add ${SKILLS_ROOT}/${name}/SKILL.md.`,
      );
    }
  }
}

const FORBIDDEN_IN_SKILLS = [
  [
    /DefaultBodyLimit|64\s*\*\s*1024\s*\*\s*1024|10\s*MiB|2\s*MB cap/i,
    "body-limit numbers belong in server-rs tests/constants (see scripts/check-node-parity-tests.mjs)",
  ],
  [
    /fv_session|flight-vis-login-v1|c8dfb2b0d238c9e3/,
    "auth cookie/HMAC details belong in server-rs/src/auth.rs tests",
  ],
  [
    /^\| Variable \|/m,
    "env var tables belong in .env.example (see env skill pointer)",
  ],
  [
    /FROM scratch|HEALTHCHECK|USER 65534/,
    "runtime image facts belong in scripts/check-dockerfile-runtime.mjs",
  ],
];

for (const rel of skillPaths) {
  if (!fs.existsSync(rel)) continue;
  const text = fs.readFileSync(rel, "utf8");
  for (const [re, fix] of FORBIDDEN_IN_SKILLS) {
    if (re.test(text)) {
      errors.push(`${rel}: restates enforceable contract. Fix: ${fix}.`);
    }
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`agent skills ok (${skillDirs.length} skills; indexed from ${AGENTS})`);
