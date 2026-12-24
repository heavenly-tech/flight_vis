#!/usr/bin/env bun
import fs from "node:fs";
import path from "node:path";

const errors = [];

const lock = fs.readFileSync("bun.lock", "utf8");
const pwMatch = lock.match(/"@playwright\/test":\s*\["@playwright\/test@([^"]+)"/);
const pwVersion = pwMatch?.[1];
if (!pwVersion) {
  errors.push("bun.lock: missing @playwright/test package entry");
}
const pipelineDir = ".woodpecker";
const workflows = fs
  .readdirSync(pipelineDir)
  .filter((f) => /\.ya?ml$/.test(f))
  .map((f) => path.join(pipelineDir, f));

let images = 0;
for (const file of workflows) {
  fs.readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      const mcr = line.match(/mcr\.microsoft\.com\/playwright:v([0-9][^-@\s]*)/);
      const local = line.match(/flight_vis-ci-playwright:([0-9][^-@\s]*)-noble/);
      if (mcr) {
        images += 1;
        if (mcr[1] !== pwVersion) {
          errors.push(
            `${file}:${i + 1}: Playwright image v${mcr[1]} but bun.lock has @playwright/test ${pwVersion}. Bump the image tag and digest to v${pwVersion}.`,
          );
        }
      }
      if (local) {
        images += 1;
        if (local[1] !== pwVersion) {
          errors.push(
            `${file}:${i + 1}: flight_vis-ci-playwright:${local[1]} but bun.lock has @playwright/test ${pwVersion}. Rebuild the local image for v${pwVersion}.`,
          );
        }
      }
      if (/playwright install/.test(line)) {
        errors.push(
          `${file}:${i + 1}: \`playwright install\` downloads browsers and apt deps at run time. Run the job in flight_vis-ci-playwright:${pwVersion}-noble (or mcr.microsoft.com/playwright:v${pwVersion}-noble).`,
        );
      }
    });
}
if (pwVersion && images === 0) {
  errors.push(
    `${pipelineDir}: no step runs in flight_vis-ci-playwright:${pwVersion}-noble (or matching mcr.microsoft.com/playwright); e2e/kiosk must use an image that matches bun.lock.`,
  );
}

const WAIT_FOR_TIMEOUT_BUDGET = 26;
let waits = 0;
for (const name of fs.readdirSync("e2e")) {
  if (!/\.ts$/.test(name)) continue;
  const file = path.join("e2e", name);
  const src = fs.readFileSync(file, "utf8");
  waits += (src.match(/waitForTimeout\(/g) ?? []).length;
  if (/__fv\w*IdleMs/.test(src) && !/\bclock\.install\(/.test(src)) {
    errors.push(
      `${file}: overrides an __fv*IdleMs timer without page.clock.install(). Install the clock and drive the timer with page.clock.fastForward().`,
    );
  }
}
if (waits > WAIT_FOR_TIMEOUT_BUDGET) {
  errors.push(
    `e2e/: ${waits} waitForTimeout() calls, budget is ${WAIT_FOR_TIMEOUT_BUDGET}. Wait on a page condition, or use page.clock for timers.`,
  );
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log(`e2e setup ok: image and lockfile at @playwright/test ${pwVersion}; ${waits}/${WAIT_FOR_TIMEOUT_BUDGET} waitForTimeout`);
