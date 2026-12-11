#!/bin/sh
# Install pinned CI tools under CI_TOOLS_ROOT (/cache/tools-<event>). Woodpecker CI only.
set -eu

usage() {
	echo "usage: scripts/ci-ensure-tools.sh sweep" >&2
	exit 2
}

mode="${1:-}"
[ -n "$mode" ] || usage

case "${CARGO_HOME:-}" in
/cache/cargo) ;;
/cache/cargo-*) ;;
*)
	echo "ci-ensure-tools: refuse (unexpected CARGO_HOME)" >&2
	exit 1
	;;
esac

event="${CI_PIPELINE_EVENT:-unknown}"
tools="${CI_TOOLS_ROOT:-/cache/tools-${event}}"
case "$tools" in
/cache/tools-* | /cache/tools) ;;
*)
	echo "ci-ensure-tools: refuse (unexpected CI_TOOLS_ROOT: ${tools})" >&2
	exit 1
	;;
esac

export PATH="${tools}/bin:${PATH}"

version_line() {
	"$@" --version 2>/dev/null || true
}

has_sweep_080() {
	ver=$(version_line cargo sweep)
	case $ver in
	*0.8.0*) return 0 ;;
	esac
	return 1
}

install_sweep() {
	if has_sweep_080; then
		echo "ci-ensure-tools: cargo-sweep 0.8.0 already present ($(version_line cargo sweep))"
		return 0
	fi
	echo "ci-ensure-tools: installing cargo-sweep 0.8.0 into ${tools}"
	cargo install cargo-sweep --version 0.8.0 --locked --root "$tools" --force
}

case "$mode" in
sweep) install_sweep ;;
*) usage ;;
esac
