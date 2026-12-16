#!/bin/sh
# Node 22 on PATH for rare kiosk fallback builds inside the rust CI image (no apt node).
set -eu
if (set -o pipefail) 2>/dev/null; then
	set -o pipefail
fi

version="${CI_NODE_VERSION:-22.23.5}"
root="/cache/node-v${version}"
case "$(uname -m)" in
x86_64 | amd64) arch=linux-x64 ;;
aarch64 | arm64) arch=linux-arm64 ;;
*)
	echo "ci-ensure-node22: unsupported arch $(uname -m)" >&2
	exit 1
	;;
esac

if [ ! -x "$root/bin/node" ]; then
	tarball="node-v${version}-${arch}.tar.xz"
	topdir="node-v${version}-${arch}"
	base="https://nodejs.org/dist/v${version}"
	echo "ci-ensure-node22: installing node v${version} (${arch}) into ${root}"
	tmp=$(mktemp -d)
	trap 'rm -rf "$tmp"' EXIT INT TERM HUP
	expected=$(curl -fsSL "${base}/SHASUMS256.txt" | awk -v f="$tarball" '$2 == f { print $1; exit }')
	if [ -z "$expected" ]; then
		echo "ci-ensure-node22: no SHA256 for ${tarball} in SHASUMS256.txt" >&2
		exit 1
	fi
	curl -fsSL "${base}/${tarball}" -o "${tmp}/${tarball}"
	if ! printf '%s  %s\n' "$expected" "${tmp}/${tarball}" | sha256sum -c -; then
		echo "ci-ensure-node22: SHA256 mismatch for ${tarball}" >&2
		exit 1
	fi
	extract="${tmp}/extract"
	mkdir -p "$extract"
	tar -xJf "${tmp}/${tarball}" -C "$extract"
	rm -rf "$root"
	mv "${extract}/${topdir}" "$root"
	rm -rf "$tmp"
	trap - EXIT INT TERM HUP
fi

export PATH="$root/bin:$PATH"
node --version
npm --version
