# flight_vis Woodpecker CI

Active workflows under `.woodpecker/`:

| File | GitHub status context | When |
|------|----------------------|------|
| `ci.yml` | `ci/woodpecker/{pr\|push}/ci` | PRs, `main` push, manual |
| `kiosk-artifacts.yml` | `ci/woodpecker/push/kiosk-artifacts` | `main` push, manual (`depends_on: [ci]`) |

Local preflight: root `justfile` recipes `fmt`, `lint`, `test`, `check` (CI invokes the same cargo/npm commands; `just` is not in the base images).

`ci` is unpinned and can run on **omarchibald (amd64)** or the **Mac mini (arm64)**. Cache volume `flight_vis-ci-cache` is per runner (name ends in `-ci-cache` so host cleanup keeps it). `CARGO_HOME` is shared per event slug (`cargo-pr` / `cargo-main`); `CARGO_TARGET_DIR` is **per-pipeline** (`target-<arch>-<slug>-p<CI_PIPELINE_NUMBER>/…`) with per-step suffixes (`fmt`/`lint`/`test`/`release-build`) so concurrent steps and workflows do not share one target tree or delete each other's nextest binaries. Artifacts stay arch-split (`scripts/ci-cargo-env.sh`, `scripts/ci-artifact-dir.sh`).

`concurrency.limit: 1` / group **`flight_vis-ci`** serializes this workflow on the Woodpecker server (omarchibald capacity is 2, but overlapping `flight_vis` CI runs still contend for the 4 GiB Optane volume and Postgres I/O).

Hung-suite fail-fast: `fmt` / `lint` / `test` wrap cargo with GNU `timeout` (5m / 10m / 15m). Woodpecker step-level `timeout:` is rejected by the server schema, so command-level timeouts are the portable guard.

`kiosk-artifacts` stays on `labels.host: omarchibald` (local Playwright image) with concurrency group **`flight_vis-kiosk`** (separate from `flight_vis-ci`) so a queued PR does not block main screenshots. If `ci` published artifacts on another agent, `scripts/ci-ensure-kiosk-artifacts.sh` rebuilds on omarchibald (arch-tagged cache miss).

Shared cache is trimmed in CI to about **3.5 GiB** (actual disk bytes via `du -s --block-size=1`, matching host `ci-clean`) so it stays under the host **4 GiB** cap. Invalid `FLIGHT_VIS_CACHE_MAX_GB` (unset, malformed, zero, or above **3.5**) skips trim entirely (fail closed; cache unchanged). Trim also drops stale peer `target-*-*-p*` dirs (keeps the current pipeline; skips dirs touched in the last 30 minutes).

Once a main cache exists (~2.3 GiB), PR `cargo-pr` plus one per-pipeline target can still press the 3.5 GiB soft cap; over-cap PR trim wipes rebuildable PR dirs while protecting `*-main` / `tools-push`.

On **`push` to `main`**, `cache-trim` deletes PR-only dirs first (`cargo-pr`, `target-*-pr*`, `tools-pull_request`) so `*-main` / `tools-push` survive; **PR caches start cold after a merge to `main`**, by design.

Workflows do **not** run on push to feature/PR branches (only `pull_request` + `push` to `main` + `manual`) so a branch push does not double-bill as push+PR.

## Pre-baked CI images

Workflows use host-local tags with `pull: false` (no registry secrets):

| Tag | Dockerfile |
|-----|------------|
| `flight_vis-ci-rust:1.100.1-bookworm` | `docker/ci/rust-bookworm.Dockerfile` |
| `flight_vis-ci-playwright:1.65.1-noble` | `docker/ci/playwright-e2e.Dockerfile` |

The `ci-images` step (`scripts/ci-ensure-host-images.sh`) builds a tag on the agent only when missing (docker.sock, no registry login). Warm agents no-op; cold agents pay the bake once. Optional force rebuild: `sh scripts/ci-build-host-images.sh`.

`scripts/ci-apt-install.sh` no-ops when packages are already present (baked image).

## Parallel Rust tests and release build

- Integration tests clone a per-test DB from a migrated `TEMPLATE` (`ClubDb::open_test`); CI runs `cargo nextest` with `.config/nextest.toml` profile `ci` (`test-threads = 2`). Test pool `acquire_timeout` is 30s so brief Postgres stalls under host load do not surface as `PoolTimedOut`.
- `fmt`, `lint` (clippy), and `test` (nextest + owner migration smoke) are separate steps with isolated `CI_CARGO_TARGET_SUFFIX` values; `release-build` uses `release-build` under the same per-pipeline target base so it can overlap them without sharing one target tree with another workflow.
- `e2e` waits for `test` so nextest and Playwright do not share the pipeline Postgres at once; `docker-image` waits for `ci-images` and `frontend` (vitest already green; image build uses `npm run build:image` without a second vitest). The docker-image step always runs (build or skip log) when path-filtered.

## Disabled: ion kiosk screenshots

`ci/disabled/kiosk-artifacts-ion.yml` is **not** loaded by Woodpecker. It referenced `from_secret: vite_cesium_ion_token`, which is not configured for this repo; while the file lived under `.woodpecker/`, **push** pipelines failed at config load (no `ci` or kiosk steps ran).

To re-enable:

1. Add Woodpecker secret `vite_cesium_ion_token`.
2. `git mv ci/disabled/kiosk-artifacts-ion.yml .woodpecker/kiosk-artifacts-ion.yml`
3. Ensure `when` is **manual only** (no `push` / `pull_request`) so `lint:woodpecker-secrets` stays green.
4. Remove the guard in `scripts/check-kiosk-workflow.sh` (lines that reject `.woodpecker/kiosk-artifacts-ion.yml`).

Status context when active (manual): `ci/woodpecker/manual/kiosk-artifacts-ion`.

`CI_ENSURE_KIOSK_ARTIFACTS=release-only` in the disabled ion workflow is unused while that file stays under `ci/disabled/` (only the standard `kiosk-artifacts.yml` path runs on `main`).
