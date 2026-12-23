#!/usr/bin/env node

import fs from "node:fs";
import {
  findIllegalComments,
  languageForFile,
  listTargetFiles,
} from "./strip-non-url-comments.mjs";

const files = listTargetFiles();
const errors = [];

for (const file of files) {
  const lang = languageForFile(file);
  if (!lang) continue;
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) continue;
  const source = buf.toString("utf8");
  const violations = findIllegalComments(source, lang);
  for (const v of violations) {
    errors.push(`${file}:${v.line}:${v.col}: disallowed comment: ${v.preview}`);
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  console.error(`\n${errors.length} disallowed comment(s) in ${files.length} scanned file(s).`);
  console.error("Fix: run `node scripts/strip-non-url-comments.mjs` or keep only URL/directive comments.");
  process.exit(1);
}

console.log(`url-only comments ok (${files.length} files)`);