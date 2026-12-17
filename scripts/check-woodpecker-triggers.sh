#!/bin/sh
# Ensure Woodpecker workflows do not fire duplicate push+PR pipelines on feature
# branches. Allowed automatic git events: pull_request, push to main only.
# Manual (and tag, if added later) remain fine.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
pipe_dir="$root/.woodpecker"

fail() {
	echo "check-woodpecker-triggers: $*" >&2
	exit 1
}

[ -d "$pipe_dir" ] || fail "missing .woodpecker/"

# Reject push triggers whose branch is not exactly main (quoted or bare).
reject_non_main_push() {
	file="$1"
	# Strip comments so commented examples do not fail the lint.
	text=$(grep -v '^[[:space:]]*#' "$file" || true)
	# Fast path: no push event at all.
	echo "$text" | grep -q 'event:[[:space:]]*push' || return 0

	# Any `branch:` line in a workflow that has `event: push` must be exactly main.
	branches=$(echo "$text" | grep -E '^[[:space:]]*branch:[[:space:]]*' || true)
	[ -n "$branches" ] || return 0
	old_ifs=$IFS
	IFS='
'
	for line in $branches; do
		case "$line" in
		*branch:[[:space:]]*main | *branch:[[:space:]]*\"main\" | *branch:[[:space:]]*\'main\')
			continue
			;;
		*)
			IFS=$old_ifs
			fail "$file: push/when branch must be main only (got: $(echo "$line" | tr -s ' '))"
			;;
		esac
	done
	IFS=$old_ifs
}

for name in $(ls "$pipe_dir" | grep -E '\.ya?ml$'); do
	reject_non_main_push "$pipe_dir/$name"
done

# ci.yml must still run on pull_request + push main + manual (required checks).
ci="$pipe_dir/ci.yml"
[ -f "$ci" ] || fail "missing .woodpecker/ci.yml"
grep -q 'event:[[:space:]]*pull_request' "$ci" || fail "ci.yml must trigger on pull_request"
grep -q 'event:[[:space:]]*push' "$ci" || fail "ci.yml must trigger on push"
grep -q 'branch:[[:space:]]*main' "$ci" || fail "ci.yml push must target main"
grep -q 'event:[[:space:]]*manual' "$ci" || fail "ci.yml must allow manual"

# Per-pipeline target isolation must stay wired (concurrent PR jobs clobber otherwise).
cargo_env="$root/scripts/ci-cargo-env.sh"
grep -q 'CI_PIPELINE_NUMBER' "$cargo_env" || fail "ci-cargo-env.sh must key CARGO_TARGET_DIR on CI_PIPELINE_NUMBER"
grep -q 'target-.*-p' "$cargo_env" || fail "ci-cargo-env.sh must use per-pipeline target-*-p* dirs"

# concurrency.limit must remain 1 for flight_vis-ci (server-side serialization).
if ! awk '
  /^concurrency:/ { in_c=1; next }
  in_c && /^[^[:space:]#]/ { in_c=0 }
  in_c && /group:[[:space:]]*flight_vis-ci/ { saw_group=1 }
  in_c && /limit:[[:space:]]*1/ { saw_limit=1 }
  END { exit (saw_group && saw_limit) ? 0 : 1 }
' "$ci"; then
	fail "ci.yml must keep concurrency.limit: 1 for group flight_vis-ci"
fi

echo "woodpecker triggers: pull_request + push main (+ manual); per-pipeline targets; concurrency 1"
