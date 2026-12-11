# flight_vis Woodpecker CI

Active workflows under `.woodpecker/`:

| File | GitHub status context | When |
|------|----------------------|------|
| `ci.yml` | `ci/woodpecker/{pr\|push}/ci` | PRs, `main`, `preview/*`, manual |
| `kiosk-artifacts.yml` | `ci/woodpecker/push/kiosk-artifacts` | `main` push, manual (`depends_on: [ci]`) |

Runners are pinned with `labels.host: omarchibald`. Shared cache volume `flight_vis-ci-cache` is trimmed in CI to about **3.5 GiB** so it stays under the host **4 GiB** cap.

## Disabled: ion kiosk screenshots

`ci/disabled/kiosk-artifacts-ion.yml` is **not** loaded by Woodpecker. It referenced `from_secret: vite_cesium_ion_token`, which is not configured for this repo; while the file lived under `.woodpecker/`, **push** pipelines failed at config load (no `ci` or kiosk steps ran).

To re-enable:

1. Add Woodpecker secret `vite_cesium_ion_token`.
2. `git mv ci/disabled/kiosk-artifacts-ion.yml .woodpecker/kiosk-artifacts-ion.yml`

Status context when active: `ci/woodpecker/push/kiosk-artifacts-ion`.