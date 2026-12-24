#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const DRY_RUN = process.argv.includes("--dry-run");

const EXCLUDED_PREFIXES = ["node_modules/", "dist/", "target/", "artifacts/"];

const DIRECTIVE_RE = new RegExp(
  [
    String.raw`///\s*<reference\b`,
    String.raw`@ts-expect-error\b`,
    String.raw`@ts-ignore\b`,
    String.raw`@ts-nocheck\b`,
    String.raw`@ts-check\b`,
    String.raw`eslint-disable-next-line\b`,
    String.raw`eslint-disable-line\b`,
    String.raw`eslint-disable\b`,
    String.raw`eslint-enable\b`,
    String.raw`prettier-ignore\b`,
    String.raw`\bc8\s+ignore\b`,
    String.raw`\bv8\s+ignore\b`,
    String.raw`\bistanbul\s+ignore\b`,
    String.raw`@vitest-environment\b`,
    String.raw`@jest-environment\b`,
    String.raw`@jest/globals\b`,
    String.raw`@jest/\w+`,
    String.raw`@vitest/\w+`,
    String.raw`@group\b`,
    String.raw`@category\b`,
    String.raw`@name\b`,
    String.raw`@description\b`,
  ].join("|"),
  "i",
);

export function classifyComment(text) {
  if (/https?:\/\//.test(text)) {
    return { keep: true, reason: "url" };
  }
  if (DIRECTIVE_RE.test(text)) {
    return { keep: true, reason: "directive" };
  }
  return { keep: false };
}

export function languageForFile(filePath) {
  if (filePath.endsWith(".rs")) return "rust";
  if (/\.(ts|tsx|js|mjs|cjs)$/.test(filePath)) return "js";
  return null;
}

export function isTargetFile(file) {
  if (file === "bun.lock" || file === "package-lock.json") return false;
  if (EXCLUDED_PREFIXES.some((p) => file.startsWith(p) || file.includes(`/${p}`))) {
    return false;
  }
  if (file.endsWith(".rs")) {
    return file.startsWith("server-rs/") && file.endsWith(".rs");
  }
  if (!/\.(ts|tsx|js|mjs|cjs)$/.test(file)) return false;
  if (file.startsWith("src/")) return true;
  if (file.startsWith("e2e/")) return true;
  if (file.startsWith("scripts/")) return true;
  if (!file.includes("/")) return true;
  return false;
}

export function listTargetFiles(cwd = process.cwd()) {
  const tracked = execFileSync("git", ["ls-files", "-z"], { cwd, encoding: "utf8" })
    .split("\0")
    .filter(Boolean);
  return tracked.filter(isTargetFile).filter((f) => fs.existsSync(path.join(cwd, f)));
}

function lineStartAt(source, start) {
  const i = source.lastIndexOf("\n", start - 1);
  return i === -1 ? 0 : i + 1;
}

function lineEndAt(source, start) {
  const i = source.indexOf("\n", start);
  return i === -1 ? source.length : i;
}

function commentLineShape(source, commentStart, commentEnd, kind) {
  const ls = lineStartAt(source, commentStart);
  const before = source.slice(ls, commentStart);
  const le = lineEndAt(source, commentStart);
  const onlyWsBefore = /^\s*$/.test(before);
  if (kind === "line") {
    const rest = source.slice(commentEnd, le);
    const fullLine = onlyWsBefore && /^\s*$/.test(rest);
    return { fullLine, trailing: !fullLine && !onlyWsBefore };
  }
  const blockOnOneLine = !source.slice(commentStart, commentEnd).includes("\n");
  if (blockOnOneLine) {
    const rest = source.slice(commentEnd, le);
    const fullLine = onlyWsBefore && /^\s*$/.test(rest);
    return { fullLine, trailing: !fullLine && !onlyWsBefore };
  }
  return { fullLine: false, trailing: false };
}

export function scanJsComments(source) {
  const comments = [];
  let i = 0;
  let regexAllowed = true;

  const markRegexDisallowed = () => {
    regexAllowed = false;
  };
  const markRegexAllowed = () => {
    regexAllowed = true;
  };

  const scanRegexLiteral = (from) => {
    let j = from + 1;
    while (j < source.length) {
      const ch = source[j];
      if (ch === "\\") {
        j += 2;
        continue;
      }
      if (ch === "[") {
        j++;
        while (j < source.length) {
          if (source[j] === "\\") {
            j += 2;
            continue;
          }
          if (source[j] === "]") {
            j++;
            break;
          }
          j++;
        }
        continue;
      }
      if (ch === "/") {
        j++;
        break;
      }
      j++;
    }
    while (j < source.length && /[gimsuvy]/.test(source[j])) j++;
    return j;
  };

  const scanString = (quote, from) => {
    let j = from + 1;
    while (j < source.length) {
      const ch = source[j];
      if (ch === "\\") {
        j += 2;
        continue;
      }
      if (ch === quote) {
        j++;
        break;
      }
      j++;
    }
    return j;
  };

  const scanTemplate = (from) => {
    let j = from + 1;
    while (j < source.length) {
      const ch = source[j];
      if (ch === "\\") {
        j += 2;
        continue;
      }
      if (ch === "`") {
        j++;
        break;
      }
      if (ch === "$" && source[j + 1] === "{") {
        j = scanJsExpression(j + 2);
        continue;
      }
      j++;
    }
    return j;
  };

  const scanJsExpression = (from) => {
    let depth = 1;
    let j = from;
    while (j < source.length && depth > 0) {
      const ch = source[j];
      if (ch === "`") {
        j = scanTemplate(j);
        continue;
      }
      if (ch === "'" || ch === '"') {
        j = scanString(ch, j);
        markRegexDisallowed();
        continue;
      }
      if (ch === "/" && source[j + 1] === "/") {
        const end = source.indexOf("\n", j);
        j = end === -1 ? source.length : end;
        continue;
      }
      if (ch === "/" && source[j + 1] === "*") {
        const end = source.indexOf("*/", j + 2);
        j = end === -1 ? source.length : end + 2;
        continue;
      }
      if (ch === "/" && regexAllowed) {
        j = scanRegexLiteral(j);
        markRegexDisallowed();
        continue;
      }
      if (ch === "{") {
        depth++;
        j++;
        markRegexAllowed();
        continue;
      }
      if (ch === "}") {
        depth--;
        j++;
        markRegexAllowed();
        continue;
      }
      if (ch === "(" || ch === "[" || ch === "," || ch === ";" || ch === ":") {
        markRegexAllowed();
        j++;
        continue;
      }
      if (ch === ")" || ch === "]") {
        markRegexDisallowed();
        j++;
        continue;
      }
      j++;
    }
    return j;
  };

  const scanLineComment = (from) => {
    let j = from + 2;
    while (j < source.length && source[j] !== "\n") j++;
    const text = source.slice(from, j);
    const { keep, reason } = classifyComment(text);
    const shape = commentLineShape(source, from, j, "line");
    comments.push({ start: from, end: j, text, keep, reason, ...shape });
    return j;
  };

  const scanBlockComment = (from) => {
    const endIdx = source.indexOf("*/", from + 2);
    const j = endIdx === -1 ? source.length : endIdx + 2;
    const text = source.slice(from, j);
    const { keep, reason } = classifyComment(text);
    const shape = commentLineShape(source, from, j, "block");
    comments.push({ start: from, end: j, text, keep, reason, ...shape });
    return j;
  };

  if (source.startsWith("#!")) {
    const nl = source.indexOf("\n");
    i = nl === -1 ? source.length : nl + 1;
    markRegexDisallowed();
  }

  while (i < source.length) {
    const ch = source[i];

    if (ch === "/" && source[i + 1] === "/") {
      i = scanLineComment(i);
      continue;
    }
    if (ch === "/" && source[i + 1] === "*") {
      i = scanBlockComment(i);
      continue;
    }
    if (ch === "/" && regexAllowed) {
      i = scanRegexLiteral(i);
      markRegexDisallowed();
      continue;
    }
    if (ch === "/" && !regexAllowed) {
      i++;
      continue;
    }
    if (ch === "'" || ch === '"') {
      i = scanString(ch, i);
      markRegexDisallowed();
      continue;
    }
    if (ch === "`") {
      i = scanTemplate(i);
      markRegexDisallowed();
      continue;
    }
    if (ch === "(" || ch === "[" || ch === "{" || ch === "," || ch === ";" || ch === ":") {
      markRegexAllowed();
      i++;
      continue;
    }
    if (ch === ")" || ch === "]" || ch === "}") {
      markRegexDisallowed();
      i++;
      continue;
    }
    if (ch === "=" || ch === "!" || ch === "?" || ch === "&" || ch === "|" || ch === "+" || ch === "-") {
      markRegexAllowed();
      i++;
      continue;
    }
    if (/[\w$]/.test(ch)) {
      markRegexDisallowed();
      while (i < source.length && /[\w$]/.test(source[i])) i++;
      continue;
    }
    if (/\d/.test(ch)) {
      markRegexDisallowed();
      i++;
      while (i < source.length && /[\w.]/.test(source[i])) i++;
      continue;
    }
    i++;
  }

  return comments;
}

export function scanRustComments(source) {
  const comments = [];
  let i = 0;

  const scanLineComment = (from) => {
    let j = from + 2;
    while (j < source.length && source[j] !== "\n") j++;
    const text = source.slice(from, j);
    const { keep, reason } = classifyComment(text);
    const shape = commentLineShape(source, from, j, "line");
    comments.push({ start: from, end: j, text, keep, reason, ...shape });
    return j;
  };

  const scanBlockComment = (from) => {
    let j = from + 2;
    let depth = 1;
    while (j < source.length && depth > 0) {
      if (source[j] === "/" && source[j + 1] === "*") {
        depth++;
        j += 2;
        continue;
      }
      if (source[j] === "*" && source[j + 1] === "/") {
        depth--;
        j += 2;
        continue;
      }
      j++;
    }
    const text = source.slice(from, j);
    const { keep, reason } = classifyComment(text);
    const shape = commentLineShape(source, from, j, "block");
    comments.push({ start: from, end: j, text, keep, reason, ...shape });
    return j;
  };

  const scanNormalString = (from) => {
    const quote = source[from];
    let j = from + 1;
    while (j < source.length) {
      const ch = source[j];
      if (ch === "\\") {
        j += 2;
        continue;
      }
      if (ch === quote) {
        j++;
        break;
      }
      j++;
    }
    return j;
  };

  const scanRawString = (from) => {
    let j = from + 1;
    let hashes = 0;
    while (source[j] === "#") {
      hashes++;
      j++;
    }
    if (source[j] !== '"') return from + 1;
    j++;
    const close = `"${"#".repeat(hashes)}`;
    while (j < source.length) {
      if (source.startsWith(close, j)) {
        return j + close.length;
      }
      j++;
    }
    return source.length;
  };

  const scanCharOrLifetime = (from) => {
    let j = from + 1;
    if (j >= source.length) return j;
    if (source[j] === "\\") {
      j++;
      if (source[j] === "u" && source[j + 1] === "{") {
        j += 2;
        while (j < source.length && source[j] !== "}") j++;
        if (source[j] === "}") j++;
      } else if (j < source.length) {
        j++;
      }
      if (j < source.length && source[j] === "'") j++;
      return j;
    }
    if (source[j] === "'") return j + 1;
    if (j + 1 < source.length && source[j + 1] === "'") {
      return j + 2;
    }
    if (source[j] === "_" || /[A-Za-z]/.test(source[j])) {
      j++;
      while (j < source.length && /[A-Za-z0-9_]/.test(source[j])) j++;
      return j;
    }
    return j;
  };

  const scanAttribute = (from) => {
    let j = from;
    if (source[j] === "#" && source[j + 1] === "!") j += 2;
    else if (source[j] === "#") j += 1;
    if (source[j] !== "[") return from + 1;
    j++;
    let depth = 1;
    while (j < source.length && depth > 0) {
      if (source[j] === "[") depth++;
      else if (source[j] === "]") depth--;
      if (source[j] === '"' || source[j] === "'") {
        const quote = source[j];
        if (quote === "'") j = scanCharOrLifetime(j);
        else j = scanNormalString(j);
        continue;
      }
      if (source[j] === "b" && (source[j + 1] === "'" || source[j + 1] === '"')) {
        if (source[j + 1] === "'") j = scanCharOrLifetime(j + 1);
        else if (source[j + 2] === "r") j = scanRawString(j + 1);
        else j = scanNormalString(j + 1);
        continue;
      }
      if (source[j] === "r" && source[j + 1] === '"') {
        j = scanRawString(j);
        continue;
      }
      if (source[j] === "r" && source[j + 1] === "#") {
        j = scanRawString(j);
        continue;
      }
      j++;
    }
    return j;
  };

  if (source.startsWith("#!") && !source.startsWith("#![")) {
    const nl = source.indexOf("\n");
    i = nl === -1 ? source.length : nl + 1;
  }

  while (i < source.length) {
    const ch = source[i];

    if (ch === "#" && (source[i + 1] === "[" || (source[i + 1] === "!" && source[i + 2] === "["))) {
      i = scanAttribute(i);
      continue;
    }

    if (ch === "r" && source[i + 1] === "#" && source[i + 2] !== '"') {
      let j = i + 2;
      while (source[j] === "#") j++;
      if (/[A-Za-z_]/.test(source[j] ?? "")) {
        while (j < source.length && /[A-Za-z0-9_]/.test(source[j])) j++;
        i = j;
        continue;
      }
    }

    if (ch === "r" && source[i + 1] === '"') {
      i = scanRawString(i);
      continue;
    }
    if (ch === "r" && source[i + 1] === "#") {
      i = scanRawString(i);
      continue;
    }
    if (ch === "b" && source[i + 1] === "r" && source[i + 2] === "#") {
      i = scanRawString(i + 1);
      continue;
    }
    if (ch === "b" && source[i + 1] === "r" && source[i + 2] === '"') {
      i = scanRawString(i + 1);
      continue;
    }
    if (ch === "b" && (source[i + 1] === '"' || source[i + 1] === "'")) {
      if (source[i + 1] === "'") i = scanCharOrLifetime(i + 1);
      else i = scanNormalString(i + 1);
      continue;
    }
    if (ch === '"') {
      i = scanNormalString(i);
      continue;
    }
    if (ch === "'") {
      i = scanCharOrLifetime(i);
      continue;
    }
    if (ch === "/" && source[i + 1] === "/") {
      i = scanLineComment(i);
      continue;
    }
    if (ch === "/" && source[i + 1] === "*") {
      i = scanBlockComment(i);
      continue;
    }
    i++;
  }

  return comments;
}

export function scanComments(source, lang) {
  return lang === "rust" ? scanRustComments(source) : scanJsComments(source);
}

export function stripCommentSpans(source, comments) {
  const sorted = [...comments].sort((a, b) => b.start - a.start);
  let result = source;
  let bytesRemoved = 0;

  for (const c of sorted) {
    if (c.keep) continue;
    let start = c.start;
    let end = c.end;
    if (c.trailing) {
      const ls = lineStartAt(result, start);
      const before = result.slice(ls, start);
      const trimmed = before.replace(/[ \t]+$/, "");
      start = ls + trimmed.length;
    } else if (c.fullLine) {
      const ls = lineStartAt(result, start);
      start = ls;
      const le = lineEndAt(result, end);
      if (le < result.length && result[le] === "\n") {
        end = le + 1;
      } else if (end <= le) {
        end = le;
      }
    }
    const removed = end - start;
    if (removed > 0) {
      bytesRemoved += removed;
      result = result.slice(0, start) + result.slice(end);
    }
  }

  result = normalizeAfterStrip(result);
  return { text: result, bytesRemoved };
}

export function normalizeAfterStrip(text) {
  const lines = text.split("\n").map((line) => (/^\s*$/.test(line) ? "" : line));
  return collapseBlankLines(lines.join("\n"));
}

export function collapseBlankLines(text) {
  const lines = text.split("\n");
  const out = [];
  let prevEmpty = false;
  for (const line of lines) {
    const empty = /^\s*$/.test(line);
    if (empty) {
      if (!prevEmpty) out.push("");
      prevEmpty = true;
    } else {
      out.push(line);
      prevEmpty = false;
    }
  }
  let joined = out.join("\n");
  if (text.endsWith("\n") && !joined.endsWith("\n")) joined += "\n";
  return joined;
}

export function stripSource(source, lang) {
  const comments = scanComments(source, lang);
  const kept = { url: 0, directive: 0 };
  let strippedCount = 0;
  for (const c of comments) {
    if (c.keep) {
      if (c.reason === "url") kept.url++;
      else if (c.reason === "directive") kept.directive++;
    } else {
      strippedCount++;
    }
  }
  const { text, bytesRemoved } = stripCommentSpans(source, comments);
  return { text, bytesRemoved, strippedCount, kept, comments };
}

export function findIllegalComments(source, lang) {
  const comments = scanComments(source, lang);
  const violations = [];
  for (const c of comments) {
    if (c.keep) continue;
    const line = source.slice(0, c.start).split("\n").length;
    const ls = lineStartAt(source, c.start);
    const col = c.start - ls + 1;
    const preview = c.text.replace(/\s+/g, " ").slice(0, 120);
    violations.push({ line, col, preview });
  }
  return violations;
}

function main() {
  const files = listTargetFiles();
  let filesChanged = 0;
  let totalBytesRemoved = 0;
  let totalStripped = 0;
  let totalKeptUrl = 0;
  let totalKeptDirective = 0;

  for (const file of files) {
    const lang = languageForFile(file);
    if (!lang) continue;
    const buf = fs.readFileSync(file);
    if (buf.includes(0)) continue;
    const source = buf.toString("utf8");
    const { text, bytesRemoved, strippedCount, kept } = stripSource(source, lang);
    totalStripped += strippedCount;
    totalKeptUrl += kept.url;
    totalKeptDirective += kept.directive;

    if (text !== source) {
      filesChanged++;
      totalBytesRemoved += bytesRemoved;
      if (!DRY_RUN) {
        fs.writeFileSync(file, text, "utf8");
      }
    }
  }

  if (DRY_RUN) {
    console.log(
      JSON.stringify(
        {
          dryRun: true,
          filesScanned: files.length,
          filesWouldChange: filesChanged,
          commentBytesWouldRemove: totalBytesRemoved,
          commentsWouldStrip: totalStripped,
          commentsKept: { url: totalKeptUrl, directive: totalKeptDirective },
        },
        null,
        2,
      ),
    );
    return;
  }

  console.log(
    JSON.stringify(
      {
        filesScanned: files.length,
        filesChanged,
        commentBytesRemoved: totalBytesRemoved,
        commentsStripped: totalStripped,
        commentsKept: { url: totalKeptUrl, directive: totalKeptDirective },
      },
      null,
      2,
    ),
  );
}

const __filename = fileURLToPath(import.meta.url);
if (process.argv[1] && path.resolve(process.argv[1]) === __filename) {
  main();
}