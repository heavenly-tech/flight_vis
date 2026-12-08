#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";

const errors = [];

const lock = JSON.parse(fs.readFileSync("package-lock.json", "utf8"));
const pwVersion = lock.packages["node_modules/@playwright/test"]?.version;
const workflowDir = ".github/workflows";
const workflows = fs
  .readdirSync(workflowDir)
  .filter((f) => /\.ya?ml$/.test(f))
  .map((f) => path.join(workflowDir, f));

let images = 0;
for (const file of workflows) {
  fs.readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, i) => {
      const image = line.match(/mcr\.microsoft\.com\/playwright:v([0-9][^-@\s]*)/);
      if (image) {
        images += 1;
        if (image[1] !== pwVersion) {
          errors.push(
            `${file}:${i + 1}: Playwright image v${image[1]} but package-lock.json has @playwright/test ${pwVersion}. Bump the image tag and digest to v${pwVersion}.`,
          );
        }
      }
      if (/playwright install/.test(line)) {
        errors.push(
          `${file}:${i + 1}: \`playwright install\` downloads browsers and apt deps at run time. Run the job in mcr.microsoft.com/playwright:v${pwVersion}-noble instead.`,
        );
      }
    });
}
if (images === 0) {
  errors.push(`${workflowDir}: no job runs in mcr.microsoft.com/playwright:v${pwVersion}-noble; e2e must use the image that matches package-lock.json.`);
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