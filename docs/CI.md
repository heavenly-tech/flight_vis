# flight_vis Woodpecker CI

Active workflows under `.woodpecker/`:

| File | GitHub status context | When |
|------|----------------------|------|
| `ci.yml` | `ci/woodpecker/{pr\|push}/ci` | PRs, `main` push, manual |
| `kiosk-artifacts.yml` | `ci/woodpecker/push/kiosk-artifacts` | `main` push, manual (`depends_on: [ci]`) |

Local preflight: root `justfile` (`fmt`, `lint`, `test`, `check`). CI runs the same cargo/npm commands (`just` is not in the base images).

Cache, concurrency, timeouts, and image bake mechanics are owned by `.woodpecker/*.yml` and `scripts/ci-*.sh` / `scripts/check-*.mjs` (including `check-ci-cache-max-bytes`, `check-woodpecker-triggers`, `check-woodpecker-secrets`, `check-kiosk-workflow`). Do not restate those numbers here.

## Pre-baked CI images

| Tag | Dockerfile |
|-----|------------|
| `flight_vis-ci-rust:1.100.1-bookworm` | `docker/ci/rust-bookworm.Dockerfile` |
| `flight_vis-ci-playwright:1.65.1-noble` | `docker/ci/playwright-e2e.Dockerfile` |

Built on miss via `scripts/ci-ensure-host-images.sh` (`pull: false`, host-local tags).

## Disabled: ion kiosk screenshots

`ci/disabled/kiosk-artifacts-ion.yml` is not loaded. It needs Woodpecker secret `vite_cesium_ion_token`. To re-enable: add the secret, `git mv` into `.woodpecker/`, keep `when` manual-only, and remove the reject in `scripts/check-kiosk-workflow.sh`.
