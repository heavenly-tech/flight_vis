#!/bin/sh
# Install Debian packages once per runner using apt caches on /cache/apt.
set -eu

mode="${1:-}"
usage() {
	echo "usage: scripts/ci-apt-install.sh rust|playwright" >&2
	exit 2
}

case "$mode" in
rust)
	pkgs="ffmpeg libssl-dev pkg-config postgresql-client jq"
	;;
playwright)
	pkgs="ffmpeg postgresql-client"
	;;
*) usage ;;
esac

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
command -v psql pg_isready ffmpeg >/dev/null
