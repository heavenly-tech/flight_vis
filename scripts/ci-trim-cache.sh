#!/bin/sh
# Best-effort trim of rebuildable workspace artifacts; bounded shared /cache (never fails the pipeline).
set -u

arch="$(uname -m)"
target="${CARGO_TARGET_DIR:-/cache/target-${arch}}"
cargo_home="${CARGO_HOME:-}"
ws="${CI_WORKSPACE:-}"
max_gb="${FLIGHT_VIS_CACHE_MAX_GB:-4}"
manifest="${CI_CARGO_MANIFEST:-server-rs/Cargo.toml}"

case "$target" in
/cache/target-*) ;;
*)
	echo "ci-trim-cache: skip (unexpected CARGO_TARGET_DIR: ${target:-<unset>})" >&2
	exit 0
	;;
esac

case "$cargo_home" in
/cache/cargo) ;;
*)
	echo "ci-trim-cache: skip (unexpected CARGO_HOME)" >&2
	exit 0
	;;
esac

if [ -z "$ws" ]; then
	echo "ci-trim-cache: skip (CI_WORKSPACE unset)" >&2
	exit 0
fi

event="${CI_PIPELINE_EVENT:-unknown}"
tools="${CI_TOOLS_ROOT:-/cache/tools-${event}}"
export PATH="${tools}/bin:${PATH}"

cache_bytes() {
	du -sb /cache 2>/dev/null | awk '{print $1}'
}

max_bytes=$((max_gb * 1024 * 1024 * 1024))
target_sweep_gb="$(awk "BEGIN {printf \"%.1f\", ${max_gb} * 5 / 8}")"

log_sizes() {
	echo "ci-cache-sizes after trim (du -sh):"
	for path in "$target" /cache/cargo/registry /cache/cargo/git /cache/npm \
		/cache/tools-pull_request /cache/tools-push /cache/tools-manual; do
		if [ -e "$path" ]; then
			echo "  $(du -sh "$path" 2>/dev/null | awk '{print $1}')  ${path}"
		fi
	done
	if [ -d /cache ]; then
		echo "  $(du -sh /cache 2>/dev/null | awk '{print $1}')  /cache (total)"
	fi
}

trim_registry_git_deps() {
	echo "ci-trim-cache: trimming registry/src, git checkouts, and target deps"
	rm -rf /cache/cargo/registry/src 2>/dev/null || true
	mkdir -p /cache/cargo/registry/src 2>/dev/null || true
	if [ -d /cache/cargo/git ]; then
		find /cache/cargo/git -mindepth 1 -maxdepth 1 -exec rm -rf {} + 2>/dev/null || true
	fi
	for deps_dir in "$target/debug/deps" "$target/release/deps"; do
		if [ -d "$deps_dir" ]; then
			echo "ci-trim-cache: removing ${deps_dir}"
			rm -rf "$deps_dir" 2>/dev/null || true
			mkdir -p "$deps_dir" 2>/dev/null || true
		fi
	done
}

enforce_size_cap() {
	bytes="$(cache_bytes)"
	if [ -z "$bytes" ] || [ "$bytes" -le "$max_bytes" ] 2>/dev/null; then
		return 0
	fi
	echo "ci-trim-cache: /cache ${bytes} bytes > cap ${max_gb} GiB (${max_bytes} bytes)"
	trim_registry_git_deps
	bytes="$(cache_bytes)"
	if [ -n "$bytes" ] && [ "$bytes" -gt "$max_bytes" ] 2>/dev/null; then
		echo "ci-trim-cache: WARNING still over cap after staged trim (${bytes} bytes > ${max_bytes} max); wiping /cache (preserving /cache/artifacts)" >&2
		find /cache -mindepth 1 -maxdepth 1 ! -name artifacts -exec rm -rf {} + 2>/dev/null || true
	fi
}

run_optional() {
	echo "+ $*"
	"$@" || echo "ci-trim-cache: warning: $* failed (ignored)" >&2
}

cd "$ws" || {
	echo "ci-trim-cache: skip (cannot cd to CI_WORKSPACE)" >&2
	exit 0
}

if ! command -v jq >/dev/null 2>&1; then
	echo "ci-trim-cache: jq missing; skipping workspace cargo clean -p" >&2
else
	echo "ci-trim-cache: cargo clean -p for workspace packages (from cargo metadata)"
	pkgs=$(cargo metadata --manifest-path "$manifest" --format-version 1 --no-deps |
		jq -r '(.workspace_members // [.packages[0].id])[] as $id | .packages[] | select(.id == $id) | .name' 2>/dev/null ||
		true)
	for pkg in $pkgs; do
		[ -n "$pkg" ] || continue
		run_optional cargo clean -p "$pkg" --manifest-path "$manifest"
	done
fi

echo "ci-trim-cache: removing incremental directories under ${target}"
find "$target" -path '*/incremental' -type d -prune -exec rm -rf {} + 2>/dev/null || true

if command -v cargo-sweep >/dev/null 2>&1 || cargo sweep --help >/dev/null 2>&1; then
	echo "ci-trim-cache: cargo sweep (--installed, --maxsize)"
	run_optional cargo sweep --installed "$ws"
	run_optional cargo sweep --maxsize "${target_sweep_gb}GiB" "$ws"
else
	echo "ci-trim-cache: cargo-sweep missing; skipping sweep" >&2
fi

enforce_size_cap
log_sizes
exit 0