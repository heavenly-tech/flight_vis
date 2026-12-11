#!/bin/sh
# Node 22 on PATH for rare kiosk fallback builds inside the rust CI image (no apt node).
set -eu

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
	echo "ci-ensure-node22: installing node v${version} (${arch}) into ${root}"
	mkdir -p "$root"
	curl -fsSL "https://nodejs.org/dist/v${version}/node-v${version}-${arch}.tar.xz" |
		tar -xJ --strip-components=1 -C "$root"
fi

export PATH="$root/bin:$PATH"
node --version
npm --version