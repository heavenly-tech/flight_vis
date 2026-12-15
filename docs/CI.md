# flight_vis Woodpecker CI

Active workflows under `.woodpecker/`:

| File | GitHub status context | When |
|------|----------------------|------|
| `ci.yml` | `ci/woodpecker/{pr\|push}/ci` | PRs, `main`, `preview/*`, manual |
| `kiosk-artifacts.yml` | `ci/woodpecker/push/kiosk-artifacts` | `main` push, manual (`depends_on: [ci]`) |

Runners are pinned with `labels.host: omarchibald`. Shared cache volume `flight_vis-ci-cache` is trimmed in CI to about **3.5 GiB** (actual disk bytes via `du -s --block-size=1`, matching host `ci-clean`) so it stays under the host **4 GiB** cap. Invalid `FLIGHT_VIS_CACHE_MAX_GB` (unset, malformed, zero, or above **3.5**) skips trim entirely (fail closed; cache unchanged).

Once a main cache exists (~2.3 GiB), a PR's own *-pr caches push /cache to ~5 GiB, over the 3.5 GiB cap; the PR trim then wipes the PR dirs, so every PR build starts cold.

On **`push` to `main`**, `cache-trim` deletes PR-only dirs first (`cargo-pr`, `target-*-pr`, `tools-pull_request`) so `*-main` / `tools-push` survive; **PR caches start cold after a merge to `main`**, by design. Pushes to other branches (e.g. `preview/*`) do not purge PR cache dirs.

## Disabled: ion kiosk screenshots

`ci/disabled/kiosk-artifacts-ion.yml` is **not** loaded by Woodpecker. It referenced `from_secret: vite_cesium_ion_token`, which is not configured for this repo; while the file lived under `.woodpecker/`, **push** pipelines failed at config load (no `ci` or kiosk steps ran).

To re-enable:

1. Add Woodpecker secret `vite_cesium_ion_token`.
2. `git mv ci/disabled/kiosk-artifacts-ion.yml .woodpecker/kiosk-artifacts-ion.yml`
3. Ensure `when` is **manual only** (no `push` / `pull_request`) so `lint:woodpecker-secrets` stays green.
4. Remove the guard in `scripts/check-kiosk-workflow.sh` (lines that reject `.woodpecker/kiosk-artifacts-ion.yml`).

Status context when active (manual): `ci/woodpecker/manual/kiosk-artifacts-ion`.

`CI_ENSURE_KIOSK_ARTIFACTS=release-only` in the disabled ion workflow is unused while that file stays under `ci/disabled/` (only the standard `kiosk-artifacts.yml` path runs on `main`).
