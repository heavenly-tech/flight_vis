#!/usr/bin/env node
import fs from "node:fs";

const DOCKERFILE = "Dockerfile";
const COMPOSE = "docker-compose.yml";
const DOCKERIGNORE = ".dockerignore";
const errors = [];

const df = fs.readFileSync(DOCKERFILE, "utf8");
const stages = [...df.matchAll(/^FROM\s+(\S+)/gm)].map((m) => m[1]);
if (!stages.length) {
  errors.push(`${DOCKERFILE}: no FROM lines`);
} else if (stages.at(-1) !== "scratch") {
  errors.push(
    `${DOCKERFILE}: final stage must be FROM scratch (got ${stages.at(-1)}). Fix: keep the musl runtime stage last.`,
  );
}

if (!/^USER 65534:65534\s*$/m.test(df)) {
  errors.push(`${DOCKERFILE}: missing USER 65534:65534 on the runtime stage`);
}

if (!/HEALTHCHECK[\s\S]*CMD\s*\[\s*"\/app\/flight_vis"\s*,\s*"healthcheck"\s*\]/.test(df)) {
  errors.push(
    `${DOCKERFILE}: HEALTHCHECK must run ["/app/flight_vis", "healthcheck"] (no shell/wget/curl)`,
  );
}

if (!/^CMD\s*\[\s*"\/app\/flight_vis"\s*\]\s*$/m.test(df)) {
  errors.push(`${DOCKERFILE}: CMD must be ["/app/flight_vis"]`);
}

for (const [key, want] of [
  ["PORT", "8080"],
  ["FLIGHT_DATA", "/data"],
  ["FLIGHT_VIS_DIST", "/app/dist"],
]) {
  const re = new RegExp(`^ENV ${key}=(\\S+)\\s*$`, "m");
  const got = df.match(re)?.[1];
  if (got !== want) {
    errors.push(`${DOCKERFILE}: ENV ${key}=${got ?? "<missing>"} must be ${want}`);
  }
}

const di = fs.existsSync(DOCKERIGNORE) ? fs.readFileSync(DOCKERIGNORE, "utf8") : "";
if (!/^server-rs\/target\s*$/m.test(di)) {
  errors.push(
    `${DOCKERIGNORE}: must list server-rs/target so local debug builds are not copied into the image`,
  );
}

const compose = fs.readFileSync(COMPOSE, "utf8");
if (!/FLIGHT_DATA:\s*\/data/.test(compose)) {
  errors.push(`${COMPOSE}: flight_vis service must set FLIGHT_DATA: /data`);
}
if (!/\.\/data:\/data/.test(compose)) {
  errors.push(`${COMPOSE}: must mount ./data:/data (host uid 65534 must own ./data)`);
}
if (!/proxy_network:[\s\S]*external:\s*true/.test(compose)) {
  errors.push(`${COMPOSE}: proxy_network must be external: true`);
}
if (!/db_shared:[\s\S]*external:\s*true/.test(compose)) {
  errors.push(`${COMPOSE}: db_shared must be external: true`);
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("dockerfile runtime + compose data mount ok");
