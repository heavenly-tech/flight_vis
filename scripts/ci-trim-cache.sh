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

purge_pr_cache_dirs_on_push() {
	[ "$event" = "push" ] || return 0
	echo "ci-trim-cache: push event; removing PR cache dirs (cargo-pr, target-*-pr, tools-pull_request)"
	for entry in /cache/*; do
		[ -e "$entry" ] || continue
		base=$(basename "$entry")
		case "$base" in
		cargo-pr | tools-pull_request) rm -rf "$entry" || warn "failed to remove ${entry}" ;;
		target-*-pr) rm -rf "$entry" || warn "failed to remove ${entry}" ;;
		esac
	done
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
	for path in "$target" "$cargo_home/registry" "$cargo_home/git" /cache/npm /cache/artifacts \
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
		target-*-main)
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

prune_artifacts

if command -v jq >/dev/null 2>&1; then
	echo "ci-trim-cache: cargo clean -p for workspace packages (from cargo metadata)"
	pkgs=$(cargo metadata --manifest-path "$manifest" --format-version 1 --no-deps |
		jq -r '(.workspace_members // [.packages[0].id])[] as $id | .packages[] | select(.id == $id) | .name' ||
		true)
	for pkg in $pkgs; do
		[ -n "$pkg" ] || continue
		run_optional cargo clean -p "$pkg" --manifest-path "$manifest"
	done
else
	warn "jq missing; skipping workspace cargo clean -p"
fi

echo "ci-trim-cache: removing incremental directories under ${target}"
if ! find "$target" -path '*/incremental' -type d -prune -exec rm -rf {} +; then
	warn "incremental cleanup had errors"
fi

if command -v cargo-sweep >/dev/null 2>&1 || cargo sweep --help >/dev/null 2>&1; then
	echo "ci-trim-cache: cargo sweep (--installed, --maxsize)"
	run_optional cargo sweep --installed "$ws"
	run_optional cargo sweep --maxsize "${target_sweep_gb}GiB" "$ws"
else
	warn "cargo-sweep missing; skipping sweep"
fi

enforce_size_cap
log_sizes
exit 0
