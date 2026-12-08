#!/usr/bin/env node
/**
 * Pin the Woodpecker CLI used by lint:woodpecker in CI (multi-arch linux agents).
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const VERSION = "v3.21.0";
const arch =
  process.arch === "x64" ? "amd64" : process.arch === "arm64" ? "arm64" : null;
if (!arch) {
  console.error(`install-woodpecker-cli: unsupported process.arch ${process.arch}`);
  process.exit(1);
}

const url = `https://github.com/woodpecker-ci/woodpecker/releases/download/${VERSION}/woodpecker-cli_linux_${arch}.tar.gz`;
const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "woodpecker-cli-"));
const tgz = path.join(tmpDir, "cli.tgz");
execFileSync("curl", ["-fsSL", "-o", tgz, url], { stdio: "inherit" });
execFileSync("tar", ["-xzf", tgz, "-C", tmpDir], { stdio: "inherit" });
const src = path.join(tmpDir, "woodpecker-cli");
const binDir = path.resolve(process.env.WOODPECKER_CLI_DIR ?? path.join(process.cwd(), ".woodpecker-bin"));
fs.mkdirSync(binDir, { recursive: true });
const dest = path.join(binDir, "woodpecker-cli");
fs.copyFileSync(src, dest);
fs.chmodSync(dest, 0o755);
execFileSync(dest, ["--version"], { stdio: "inherit" });
console.log(`woodpecker-cli installed at ${dest}`);