#!/usr/bin/env node
import fs from "node:fs";

const errors = [];

function mustContain(file, needles, label) {
  if (!fs.existsSync(file)) {
    errors.push(`${file}: missing (${label})`);
    return;
  }
  const text = fs.readFileSync(file, "utf8");
  for (const needle of needles) {
    if (!text.includes(needle)) {
      errors.push(
        `${file}: missing parity anchor ${JSON.stringify(needle)} (${label}). Fix: restore the test/constant; do not restate it in .agents/skills/node-parity.`,
      );
    }
  }
}

mustContain(
  "server-rs/src/auth.rs",
  [
    'pub const COOKIE: &str = "fv_session"',
    'const SALT: &[u8] = b"flight-vis-login-v1"',
    "v1.1700604800.c8dfb2b0d238c9e31dfe63622d8cd6975c0bc3be1c3052a7525f4adea25774ee",
    "fn token_is_byte_identical_to_node",
    "fn parses_cookie_and_sanitizes_next",
    "account_login_landing_path",
  ],
  "auth cookie/HMAC/next",
);

mustContain(
  "server-rs/src/store.rs",
  ["fn normalize_slug", "fn is_valid_slug", "const RESERVED", '"Invalid slug"'],
  "slug normalize/validate",
);

mustContain(
  "server-rs/src/main.rs",
  ["DefaultBodyLimit::max(64 * 1024 * 1024)"],
  "flight router 64 MiB body limit",
);

mustContain(
  "server-rs/src/flights.rs",
  ["fn flight_write_accepts_body_over_two_megabytes"],
  "PUT over Axum 2 MiB default",
);

mustContain(
  "server-rs/src/club/gpx_parse.rs",
  ["pub const GPX_IMPORT_MAX_BYTES: usize = 10 * 1024 * 1024"],
  "GPX import 10 MiB cap",
);

mustContain(
  "server-rs/src/video.rs",
  ['"vid-"', "fn is_valid_video_id", '"Invalid video id"', '"could not store video"'],
  "video id + error bodies",
);

mustContain(
  "server-rs/src/static_files.rs",
  ["fn join_resolves_subpaths", "fn hashed_asset_matches_node_regex", "fn temp_dist"],
  "static path join + cache headers",
);

mustContain(
  "server-rs/src/club/demo_library.rs",
  [
    'pub const DEMO_IMPORT_CLIENT_UUID: &str = "vuelo-demo-library-v1"',
    "include_bytes!",
    "vuelo5.gpx",
  ],
  "per-account demo GPX embed",
);

mustContain(
  "server-rs/src/club/demo_library_tests.rs",
  [
    "fn demo_not_reseeded_after_delete_or_second_call",
    "fn failed_demo_seed_leaves_demo_seeded_at_null",
  ],
  "demo seed idempotency",
);

if (!fs.existsSync("public/samples/vuelo5.gpx")) {
  errors.push("public/samples/vuelo5.gpx: missing embedded demo GPX source");
}

if (errors.length) {
  console.error(errors.join("\n"));
  process.exit(1);
}
console.log("node-parity test anchors ok");
