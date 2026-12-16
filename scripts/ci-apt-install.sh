#!/bin/sh
# Install Debian packages once per runner using apt caches on /cache/apt.
# Prefer pre-baked images (flight_vis-ci-rust / flight_vis-ci-playwright); skip apt when present.
set -eu

mode="${1:-}"
usage() {
	echo "usage: scripts/ci-apt-install.sh rust|playwright|jq" >&2
	exit 2
}

case "$mode" in
rust)
	pkgs="ffmpeg libssl-dev pkg-config postgresql-client jq"
	;;
playwright)
	pkgs="ffmpeg postgresql-client"
	;;
jq)
	pkgs="jq"
	;;
*) usage ;;
esac

have_all=1
case "$mode" in
jq)
	command -v jq >/dev/null || have_all=0
	;;
rust)
	command -v psql >/dev/null && command -v pg_isready >/dev/null && command -v ffmpeg >/dev/null && command -v jq >/dev/null && command -v pkg-config >/dev/null || have_all=0
	# libssl headers: pkg-config openssl is enough signal the -dev package is present.
	if [ "$have_all" = 1 ]; then
		pkg-config --exists openssl 2>/dev/null || have_all=0
	fi
	;;
playwright)
	command -v psql >/dev/null && command -v pg_isready >/dev/null && command -v ffmpeg >/dev/null || have_all=0
	;;
esac

if [ "$have_all" = 1 ]; then
	echo "ci-apt-install: ${mode} packages already present (pre-baked image or prior install); skip"
	exit 0
fi

mkdir -p /cache/apt/archives /cache/apt/lists/partial

export DEBIAN_FRONTEND=noninteractive
apt-get \
	-o Dir::Cache::archives=/cache/apt/archives \
	-o Dir::State::lists=/cache/apt/lists \
	-o Acquire::Retries=5 \
	-o Dir::Etc::SourceList=/etc/apt/sources.list \
	-o Dir::Etc::SourceParts=/etc/apt/sources.list.d \
	update
apt-get \
	-o Dir::Cache::archives=/cache/apt/archives \
	-o Dir::State::lists=/cache/apt/lists \
	-o Acquire::Retries=5 \
	-y --no-install-recommends install $pkgs
case "$mode" in
jq) command -v jq >/dev/null ;;
*)
	command -v psql pg_isready ffmpeg >/dev/null
	;;
esac
