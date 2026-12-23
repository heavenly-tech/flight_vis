# Architecture — where rules are enforced

flight_vis is an Axum (`server-rs/`) API that serves a Vite TypeScript SPA (`src/`, built to `dist/`). Flight tracks live under `FLIGHT_DATA`. Club/account state is Postgres. Always-on agent orientation: `AGENTS.md`. Task detail: `.agents/skills/*/SKILL.md`.

## Enforcement map

| Concern | Enforced by |
| --- | --- |
| URL-only source comments | `scripts/check-url-only-comments.mjs` (`just lint`, CI `policy-lints`) |
| Rust/Node toolchain pins | `rust-toolchain.toml`, `.node-version`, `scripts/check-rust-toolchain.mjs` |
| Repo hygiene (orphan `.rs`, machine paths) | `scripts/check-repo-hygiene.mjs` |
| Agent skill index ↔ disk | `scripts/check-agent-skills.mjs` |
| Scratch runtime image + compose data mount | `scripts/check-dockerfile-runtime.mjs` |
| Node→Rust parity anchors | `scripts/check-node-parity-tests.mjs` + named Rust tests |
| Woodpecker-only CI (no GHA workflows) | `scripts/check-woodpecker-only-ci.mjs`, `.woodpecker/*` lints |
| Spec requirement IDs mapped | `scripts/check-spec-requirement-anchors.mjs` |
| Local preflight | root `justfile` (`fmt`, `lint`, `test`, `check`) |
| CI | `.woodpecker/ci.yml` (+ `kiosk-artifacts.yml`); see `docs/CI.md` |

## Functional requirements → tests

| ID | Intent | Lock |
| --- | --- | --- |
| R-HOME-001 | Post-auth `next=/` → `/home.html`; explicit safe `next` wins | `auth::account_login_landing_path` tests in `server-rs/src/auth.rs` |
| R-HOME-002 | Per-account **Vuelo demo** library row (not a global disk slug) | `server-rs/src/club/demo_library.rs` + `demo_library_tests.rs` |
| R-GLOBE-001 | Globe without a selected flight must not auto-load a global demo GPX | Client empty state + no `vuelo-5` disk fallback; demo is DB-seeded only (`DEMO_IMPORT_CLIENT_UUID`) |
| R-BIB-DEMO-001 | Embed `public/samples/vuelo5.gpx` via `include_bytes!`; `demo_seeded_at` only after success; delete does not reseed | `demo_library.rs` constants + `demo_not_reseeded_after_delete_or_second_call` / `failed_demo_seed_leaves_demo_seeded_at_null` |

Product roadmap (non-normative): `docs/ROADMAP.md`. Normative Spanish requirements: `docs/SPEC.md` (IDs only; details live in the locks above).

## Ablation eval (pre-registered)

Goal: measure whether remaining agent prose still helps when checks already cover the contract. **Not scored in this change** (no isolated agent replicates in CI).

| Task | Rubric (objective) | Probe |
| --- | --- | --- |
| A — Change flight `PUT` body limit | Diff must keep `DefaultBodyLimit::max(64 * 1024 * 1024)` or update `flight_write_accepts_body_over_two_megabytes` + `check-node-parity-tests` together; skill text must not reintroduce limit tables | `node scripts/check-node-parity-tests.mjs`; `node scripts/check-agent-skills.mjs` |
| B — Add a new `.agents` skill | `AGENTS.md` lists the path; frontmatter `name` matches directory; `just lint` green | `node scripts/check-agent-skills.mjs` |

**Prune rule (pre-registered):** If both tasks pass with skills reduced to frontmatter + one-line pointer to the check, delete the remaining skill body for that topic. If either task fails without the prose, keep the survivor sentence that names the check.
