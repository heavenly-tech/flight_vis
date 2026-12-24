#!/bin/sh
set -eu
if (set -o pipefail) 2>/dev/null; then
	set -o pipefail
fi

version="${CI_BUN_VERSION:-1.5.0}"
root="/cache/bun-v${version}"
case "$(uname -m)" in
x86_64 | amd64) arch=x64 ;;
aarch64 | arm64) arch=aarch64 ;;
*)
	echo "ci-ensure-bun: unsupported arch $(uname -m)" >&2
	exit 1
	;;
esac

if [ ! -x "$root/bin/bun" ]; then
	tarball="bun-linux-${arch}.zip"
	base="https://github.com/oven-sh/bun/releases/download/bun-v${version}"
	echo "ci-ensure-bun: installing bun v${version} (${arch}) into ${root}"
	tmp=$(mktemp -d)
	curl -fsSL "${base}/${tarball}" -o "${tmp}/${tarball}"
	python3 - "${tmp}/${tarball}" "${tmp}/extract" <<'PY'
import sys, zipfile
from pathlib import Path
src, dest = Path(sys.argv[1]), Path(sys.argv[2])
dest.mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(src) as zf:
    zf.extractall(dest)
PY
	rm -rf "$root"
	mkdir -p "$root/bin"
	mv "${tmp}/extract/bun-linux-${arch}/bun" "$root/bin/bun"
	chmod +x "$root/bin/bun"
	rm -rf "$tmp"
fi

export PATH="$root/bin:$PATH"
bun --version
