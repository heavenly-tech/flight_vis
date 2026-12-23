#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import fs from "node:fs";

const SOURCE = "rust-toolchain.toml";
const channel = fs.readFileSync(SOURCE, "utf8").match(/^channel\s*=\s*"([^"]+)"/m)?.[1];
if (!channel) {
  console.error(`${SOURCE}: no [toolchain] channel = "..." line`);
  process.exit(1);
}

const SKIP = new Set([SOURCE, "package-lock.json", "server-rs/Cargo.lock", "scripts/check-rust-toolchain.mjs"]);
const channelRe = channel.replace(/\./g, "\\.");
const allowedRustImage = new RegExp(`\\brust:(?:\\$\\{RUST_VERSION\\}|${channelRe}(?:-|$|@))`);

const RULES = [
  [/cargo \+\S+/, `drop the +toolchain; rustup reads ${SOURCE} from the repo root`],
  [/rustup (?:default|override set|toolchain install) \S*\d/, `run \`rustup toolchain install\` with no version; it reads ${SOURCE}`],
  [/dtolnay\/rust-toolchain@/, `use rustup with ${SOURCE} instead of dtolnay/rust-toolchain`],
  [/^\s*toolchain:\s*\S*\d/, `drop the toolchain: input; ${SOURCE} is the source`],
];

const errors = [];
const tracked = execFileSync("git", ["ls-files", "-z"], { encoding: "utf8" }).split("\0");
for (const file of tracked) {
  if (!file || SKIP.has(file) || !fs.existsSync(file)) continue;
  const buf = fs.readFileSync(file);
  if (buf.includes(0)) continue;
  buf
    .toString("utf8")
    .split("\n")
    .forEach((line, i) => {
      if (/\brust:\d/.test(line) && !allowedRustImage.test(line)) {
        errors.push(
          `${file}:${i + 1}: hardcoded Rust toolchain (${line.trim()}). Fix: use rust:${channel}-alpine or rust:${channel}-bookworm, or rust:\${RUST_VERSION} in the Dockerfile; bump channel in ${SOURCE}.`,
        );
      }
      for (const [re, fix] of RULES) {
        if (re.test(line)) errors.push(`${file}:${i + 1}: hardcoded Rust toolchain (${line.trim()}). Fix: ${fix}.`);
      }
    });
}

const dockerArg = fs.readFileSync("Dockerfile", "utf8").match(/^ARG RUST_VERSION=(\S+)$/m)?.[1];
if (dockerArg !== channel) {
  errors.push(
    `Dockerfile: ARG RUST_VERSION=${dockerArg ?? "<missing>"} must equal ${SOURCE} channel ${channel}. Change the channel in ${SOURCE}.`,
  );
}

const NODE_SOURCE = ".node-version";
const nodePin = fs.existsSync(NODE_SOURCE)
  ? fs.readFileSync(NODE_SOURCE, "utf8").trim().split(/\s+/)[0]
  : "";
if (!nodePin) {
  errors.push(`${NODE_SOURCE}: missing Node pin (expected a version like 22.23.5)`);
} else {
  const nodeRe = new RegExp(String.raw`\bnode:${nodePin.replace(/\./g, "\\.")}(?:-|$|@)`);
  const nodeSkip = new Set([NODE_SOURCE, "package-lock.json", "scripts/check-rust-toolchain.mjs"]);
  for (const file of tracked) {
    if (!file || nodeSkip.has(file) || !fs.existsSync(file)) continue;
    const buf = fs.readFileSync(file);
    if (buf.includes(0)) continue;
    buf
      .toString("utf8")
      .split("\n")
      .forEach((line, i) => {
        if (/\bnode:\d/.test(line) && !nodeRe.test(line)) {
          errors.push(
            `${file}:${i + 1}: hardcoded Node image (${line.trim()}). Fix: use node:${nodePin}-… or bump ${NODE_SOURCE}.`,
          );
        }
      });
  }
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`Rust ${channel} from ${SOURCE}; Node ${nodePin} from ${NODE_SOURCE}; no other pins`);