#!/usr/bin/env node
/**
 * Prepare CI for Playwright: ensure Postgres exists and seed disk flight `vuelo-5`
 * for globe specs (map-first home removed the global boot-time disk seed).
 * Demo pilots/club are seeded by the Rust API on boot (FLIGHT_CLUB_SEED_DEMO).
 */
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const dataDir = process.env.FLIGHT_DATA ?? join(root, "data");
const slug = "vuelo-5";
const flightDir = join(dataDir, "flights", slug);
const metaSrc = join(root, "server-rs/tests/fixtures/prod-meta/vuelo-5.json");
const trackSrc = join(root, "public/samples/vuelo5.gpx");

const url =
  process.env.DATABASE_URL ??
  "postgres://postgres:postgres@127.0.0.1:5432/flight_vis_test";

mkdirSync(flightDir, { recursive: true });
writeFileSync(join(flightDir, "meta.json"), readFileSync(metaSrc, "utf8"));
copyFileSync(trackSrc, join(flightDir, "track"));

console.log(`e2e-seed: using ${url.replace(/:[^:@/]+@/, ":***@")}`);
console.log(`e2e-seed: wrote disk flight ${slug} under ${flightDir}`);