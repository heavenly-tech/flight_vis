#!/bin/sh
# Best-effort trim of rebuildable workspace artifacts; bounded shared /cache (never fails the pipeline).
set -u

ws="${CI_WORKSPACE:-}"
manifest="${CI_CARGO_MANIFEST:-server-rs/Cargo.toml}"

. "$(dirname "$0")/ci-cache-gb-bytes.sh"

warn() {
	echo "ci-trim-cache: warning: $*" >&2
}

if ! max_gb=$(ci_parse_cache_max_gb "${FLIGHT_VIS_CACHE_MAX_GB:-}"); then
	warn "invalid or unset FLIGHT_VIS_CACHE_MAX_GB; skipping trim (fail closed, cache unchanged)"
	exit 0
fi
# Shared volume hard cap is 4 GiB (host ci-clean); trim below that so main runs are not wiped idle.
max_bytes=$(ci_cache_max_bytes_from_gb "$max_gb")
target_sweep_gb=$(ci_cache_sweep_max_gib_from_gb "$max_gb")

run_optional() {
	echo "+ $*"
	if ! "$@"; then
		warn "$* failed (ignored)"
	fi
}

if [ -z "$ws" ]; then
	echo "ci-trim-cache: skip (CI_WORKSPACE unset)" >&2
	exit 0
fi

cargo_env=$(sh "$(dirname "$0")/ci-cargo-env.sh") || exit $?
eval "$cargo_env"
target="$CARGO_TARGET_DIR"
cargo_home="$CARGO_HOME"

case "$target" in
/cache/target-*-*) ;;
*)
	echo "ci-trim-cache: skip (unexpected CARGO_TARGET_DIR: ${target})" >&2
	exit 0
	;;
esac

case "$cargo_home" in
/cache/cargo-*) ;;
*)
	echo "ci-trim-cache: skip (unexpected CARGO_HOME)" >&2
	exit 0
	;;
esac

event="${CI_PIPELINE_EVENT:-unknown}"
tools="${CI_TOOLS_ROOT:-/cache/tools-${event}}"
export PATH="${tools}/bin:${PATH}"

artifact_commit_dirs() {
	find /cache/artifacts -mindepth 1 -maxdepth 1 -type d \
		! -name '.lock-*' \
		! -name '*.staging.*'
}

cache_bytes() {
	if ! bytes=$(ci_du_disk_bytes /cache); then
		warn "du disk-bytes for /cache failed"
		return 1
	fi
	echo "$bytes"
}

# Drop finished/cancelled peer pipeline target trees so per-pipeline dirs stay
# under the 4 GiB volume cap. Never remove the current pipeline's target.
# Skip very fresh dirs (mmin -30) in case concurrency.limit fails and a peer
# is still running. Also drop legacy shared target-*-{pr,main} dirs (pre
# per-pipeline layout) that caused cross-workflow nextest binary clobbers.
prune_stale_pipeline_targets() {
	[ -d /cache ] || return 0
	echo "ci-trim-cache: pruning stale/legacy target dirs (keep current, skip mmin -30)"
	current_base=$(basename "$target")
	# release-build nests under the pipeline base; peel one level when needed.
	case "$current_base" in
	release-build | *-build)
		current_base=$(basename "$(dirname "$target")")
		;;
	esac
	for entry in /cache/target-*; do
		[ -e "$entry" ] || continue
		base=$(basename "$entry")
		case "$base" in
		target-*-*-p*)
			[ "$base" = "$current_base" ] && continue
			;;
		target-*-pr | target-*-main)
			# Legacy shared trees (no -pN): always candidates for removal.
			;;
		*)
			continue
			;;
		esac
		# Still warm: another workflow may own it.
		if find "$entry" -maxdepth 0 -mmin -30 2>/dev/null | grep -q .; then
			echo "ci-trim-cache: keep fresh peer target ${entry}"
			continue
		fi
		echo "ci-trim-cache: purged stale/legacy target ${entry}"
		rm -rf "$entry" || warn "failed to remove ${entry}"
	done
}

purge_pr_cache_dirs_on_push() {
	[ "$event" = "push" ] || return 0
	[ "${CI_COMMIT_BRANCH:-}" = "main" ] || return 0
	echo "ci-trim-cache: push to main; scanning for PR cache dirs (cargo-pr, target-*-pr*, tools-pull_request)"
	purged=0
	for entry in /cache/*; do
		[ -e "$entry" ] || continue
		base=$(basename "$entry")
		case "$base" in
		cargo-pr | tools-pull_request)
			echo "ci-trim-cache: purged PR cache dir ${entry}"
			rm -rf "$entry" || warn "failed to remove ${entry}"
			purged=1
			;;
		target-*-pr | target-*-pr-*)
			echo "ci-trim-cache: purged PR cache dir ${entry}"
			rm -rf "$entry" || warn "failed to remove ${entry}"
			purged=1
			;;
		esac
	done
	if [ "$purged" -eq 0 ]; then
		echo "ci-trim-cache: push to main; no PR cache dirs to purge"
	fi
}

log_cache_cap_status() {
	bytes="$(cache_bytes)" || bytes="unknown"
	echo "ci-trim-cache: /cache ${bytes} bytes (du --block-size=1), cap ${max_gb} GiB = ${max_bytes} bytes"
}

run_optional_cargo_sweep() {
	desc="$1"
	shift
	echo "+ $*"
	if ! "$@"; then
		warn "${desc} failed (manifest ${manifest_path:-unknown}; cargo workspace ${cargo_workspace_dir:-unknown})"
	fi
}

prune_artifacts() {
	[ -d /cache/artifacts ] || return 0
	echo "ci-trim-cache: pruning old artifact dirs under /cache/artifacts"
	# Drop commit artifact dirs not touched in 24h (mmin, not mtime +1).
	if find /cache/artifacts -mindepth 1 -maxdepth 1 -type d \
		! -name '.lock-*' ! -name '*.staging.*' -mmin +1440 2>/dev/null | grep -q .; then
		find /cache/artifacts -mindepth 1 -maxdepth 1 -type d \
			! -name '.lock-*' ! -name '*.staging.*' -mmin +1440 -exec rm -rf {} + ||
			warn "artifact prune (mmin) had errors"
	fi
	count=$(artifact_commit_dirs 2>/dev/null | wc -l | tr -d ' ')
	if [ "$count" -gt 8 ]; then
		artifact_commit_dirs -printf '%T@ %p\n' 2>/dev/null |
			LC_ALL=C sort -n |
			head -n "$((count - 8))" |
			while read -r _ts path; do
				rm -rf "$path" || warn "failed to remove old artifact dir ${path}"
			done
	fi
	find /cache/artifacts -mindepth 1 -maxdepth 1 -type d -name '*.staging.*' -mmin +60 -exec rm -rf {} + ||
		warn "staging artifact prune had errors"
}

log_sizes() {
	echo "ci-cache-sizes after trim (du -sh; cap uses du -s --block-size=1):"
	for path in "$target" "$cargo_home/registry" "$cargo_home/git" /cache/bun /cache/artifacts \
		/cache/tools-pull_request /cache/tools-push /cache/tools-manual; do
		if [ -e "$path" ]; then
			if du -sh "$path" 2>/dev/null | awk '{print "  "$1"  '"$path"'"}'; then
				:
			else
				warn "du -sh failed for ${path}"
			fi
		fi
	done
	if [ -d /cache ]; then
		du -sh /cache 2>/dev/null | awk '{print "  "$1"  /cache (total)"}' || warn "du -sh /cache failed"
	fi
}

trim_registry_git_deps() {
	echo "ci-trim-cache: trimming registry/src, git checkouts, and target deps"
	if ! rm -rf "$cargo_home/registry/src"; then
		warn "rm registry/src failed"
	fi
	mkdir -p "$cargo_home/registry/src" || warn "mkdir registry/src failed"
	if [ -d "$cargo_home/git" ]; then
		find "$cargo_home/git" -mindepth 1 -maxdepth 1 -exec rm -rf {} + || warn "trim cargo/git failed"
	fi
	for deps_dir in "$target/debug/deps" "$target/release/deps"; do
		if [ -d "$deps_dir" ]; then
			echo "ci-trim-cache: removing ${deps_dir}"
			rm -rf "$deps_dir" || warn "rm ${deps_dir} failed"
			mkdir -p "$deps_dir" || warn "mkdir ${deps_dir} failed"
		fi
	done
}

wipe_cache_except_protected() {
	for entry in /cache/*; do
		[ -e "$entry" ] || continue
		base=$(basename "$entry")
		case "$base" in
		artifacts) continue ;;
		cargo-main)
			[ "$event" = "pull_request" ] && continue
			;;
		target-*-main | target-*-main-*)
			[ "$event" = "pull_request" ] && continue
			;;
		tools-push | tools-manual)
			[ "$event" = "pull_request" ] && continue
			;;
		node-v*)
			[ "$event" = "pull_request" ] && continue
			;;
		esac
		rm -rf "$entry" || warn "failed to remove ${entry}"
	done
}

enforce_size_cap() {
	bytes="$(cache_bytes)" || bytes=""
	if [ -z "$bytes" ] || [ "$bytes" -le "$max_bytes" ] 2>/dev/null; then
		return 0
	fi
	echo "ci-trim-cache: /cache ${bytes} bytes > cap ${max_gb} GiB (${max_bytes} bytes)"
	prune_artifacts
	trim_registry_git_deps
	bytes="$(cache_bytes)" || bytes=""
	if [ -n "$bytes" ] && [ "$bytes" -gt "$max_bytes" ] 2>/dev/null; then
		if [ "$event" = "pull_request" ]; then
			warn "still over cap after staged trim; PR trim skips main cargo/target dirs"
		else
			warn "still over cap after staged trim; wiping cache except protected dirs"
		fi
		wipe_cache_except_protected || warn "cache wipe had errors"
	fi
}

cd "$ws" || {
	echo "ci-trim-cache: skip (cannot cd to CI_WORKSPACE)" >&2
	exit 0
}

purge_pr_cache_dirs_on_push
prune_stale_pipeline_targets

log_cache_cap_status

manifest_path="$ws/$manifest"
if [ ! -f "$manifest_path" ]; then
	warn "missing Cargo manifest ${manifest_path} (CI_WORKSPACE=${ws}); skipping cargo clean -p and cargo sweep"
	manifest_path=
	cargo_workspace_dir=
else
	cargo_workspace_dir=$(dirname "$manifest_path")
fi

prune_artifacts

if [ -n "$manifest_path" ]; then
	echo "ci-trim-cache: cargo clean -p flight_vis (--manifest-path ${manifest_path})"
	run_optional cargo clean -p flight_vis --manifest-path "$manifest_path"
fi

echo "ci-trim-cache: removing incremental directories under ${target}"
if ! find "$target" -path '*/incremental' -type d -prune -exec rm -rf {} +; then
	warn "incremental cleanup had errors"
fi

if [ -z "$cargo_workspace_dir" ]; then
	:
elif command -v cargo-sweep >/dev/null 2>&1 || cargo sweep --help >/dev/null 2>&1; then
	echo "ci-trim-cache: cargo sweep (--installed, --maxsize) in ${cargo_workspace_dir}"
	run_optional_cargo_sweep "cargo sweep --installed" cargo sweep --installed "$cargo_workspace_dir"
	run_optional_cargo_sweep "cargo sweep --maxsize" cargo sweep --maxsize "${target_sweep_gb}GiB" "$cargo_workspace_dir"
else
	warn "cargo-sweep missing; skipping sweep (${manifest_path})"
fi

enforce_size_cap
log_sizes
exit 0
