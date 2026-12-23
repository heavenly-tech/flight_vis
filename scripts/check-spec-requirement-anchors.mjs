#!/usr/bin/env node
import fs from "node:fs";

const SPEC = "docs/SPEC.md";
const ARCH = "docs/ARCHITECTURE.md";
const errors = [];

if (!fs.existsSync(SPEC)) {
  console.error(`${SPEC}: missing`);
  process.exit(1);
}
if (!fs.existsSync(ARCH)) {
  console.error(`${ARCH}: missing (requirement → enforcement map)`);
  process.exit(1);
}

const spec = fs.readFileSync(SPEC, "utf8");
const arch = fs.readFileSync(ARCH, "utf8");
const ids = [...spec.matchAll(/\b(R-[A-Z]+(?:-[A-Z]+)?-\d{3})\b/g)].map((m) => m[1]);
const unique = [...new Set(ids)];

if (!unique.length) {
  errors.push(`${SPEC}: no R-* requirement ids found`);
}

for (const id of unique) {
  if (!arch.includes(id)) {
    errors.push(
      `${ARCH}: must map ${id} to its enforcing test/check. Fix: add a row in the requirements table.`,
    );
  }
}

const REQUIRED_IDS = ["R-HOME-001", "R-HOME-002", "R-GLOBE-001", "R-BIB-DEMO-001"];
for (const id of REQUIRED_IDS) {
  if (!unique.includes(id)) {
    errors.push(`${SPEC}: missing required id ${id}`);
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`spec requirement anchors ok (${unique.length} ids → ${ARCH})`);
