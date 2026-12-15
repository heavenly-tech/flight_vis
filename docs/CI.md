# flight_vis Woodpecker CI

Active workflows under `.woodpecker/`:

| File | GitHub status context | When |
|------|----------------------|------|
| `ci.yml` | `ci/woodpecker/{pr\|push}/ci` | PRs, `main`, `preview/*`, manual |
| `kiosk-artifacts.yml` | `ci/woodpecker/push/kiosk-artifacts` | `main` push, manual (`depends_on: [ci]`) |

`ci` is unpinned and can run on **omarchibald (amd64)** or the **Mac mini (arm64)**. Cache volume `flight_vis-ci-cache` is per runner; `CARGO_HOME` / `CARGO_TARGET_DIR` / artifacts are arch-split (`scripts/ci-cargo-env.sh`, `scripts/ci-artifact-dir.sh`).

`kiosk-artifacts` stays on `labels.host: omarchibald` (local Playwright image) with concurrency group **`flight_vis-kiosk`** (separate from `flight_vis-ci`) so a queued PR does not block main screenshots. If `ci` published artifacts on another agent, `scripts/ci-ensure-kiosk-artifacts.sh` rebuilds on omarchibald (arch-tagged cache miss).

Shared cache is trimmed in CI to about **3.5 GiB** (actual disk bytes via `du -s --block-size=1`, matching host `ci-clean`) so it stays under the host **4 GiB** cap. Invalid `FLIGHT_VIS_CACHE_MAX_GB` (unset, malformed, zero, or above **3.5**) skips trim entirely (fail closed; cache unchanged).

Once a main cache exists (~2.3 GiB), a PR's own *-pr caches push /cache to ~5 GiB, over the 3.5 GiB cap; the PR trim then wipes the PR dirs, so every PR build starts cold.

On **`push` to `main`**, `cache-trim` deletes PR-only dirs first (`cargo-pr`, `target-*-pr`, `tools-pull_request`) so `*-main` / `tools-push` survive; **PR caches start cold after a merge to `main`**, by design. Pushes to other branches (e.g. `preview/*`) do not purge PR cache dirs.

## Pre-baked CI images (host step)

Workflows use host-local tags with `pull: false` (no registry secrets):

| Tag | Dockerfile |
|-----|------------|
| `flight_vis-ci-rust:1.100.1-bookworm` | `docker/ci/rust-bookworm.Dockerfile` |
| `flight_vis-ci-playwright:1.65.1-noble` | `docker/ci/playwright-e2e.Dockerfile` |

Build on **each** agent that will run `ci` or kiosk:

```bash
sh scripts/ci-build-host-images.sh
# or:
docker build -t flight_vis-ci-rust:1.100.1-bookworm -f docker/ci/rust-bookworm.Dockerfile .
docker build -t flight_vis-ci-playwright:1.65.1-noble -f docker/ci/playwright-e2e.Dockerfile .
```

`scripts/ci-apt-install.sh` no-ops when packages are already present (baked image).

## Parallel Rust tests and release build

- Integration tests clone a per-test DB from a migrated `TEMPLATE` (`ClubDb::open_test`); CI runs `cargo nextest` with `.config/nextest.toml` profile `ci` (`test-threads = 4`).
- `release-build` is a separate step with `CI_CARGO_TARGET_SUFFIX=release-build` so `e2e` can overlap the `rust` test/clippy work.

## Disabled: ion kiosk screenshots

`ci/disabled/kiosk-artifacts-ion.yml` is **not** loaded by Woodpecker. It referenced `from_secret: vite_cesium_ion_token`, which is not configured for this repo; while the file lived under `.woodpecker/`, **push** pipelines failed at config load (no `ci` or kiosk steps ran).

To re-enable:

1. Add Woodpecker secret `vite_cesium_ion_token`.
2. `git mv ci/disabled/kiosk-artifacts-ion.yml .woodpecker/kiosk-artifacts-ion.yml`
3. Ensure `when` is **manual only** (no `push` / `pull_request`) so `lint:woodpecker-secrets` stays green.
4. Remove the guard in `scripts/check-kiosk-workflow.sh` (lines that reject `.woodpecker/kiosk-artifacts-ion.yml`).

Status context when active (manual): `ci/woodpecker/manual/kiosk-artifacts-ion`.

`CI_ENSURE_KIOSK_ARTIFACTS=release-only` in the disabled ion workflow is unused while that file stays under `ci/disabled/` (only the standard `kiosk-artifacts.yml` path runs on `main`).
