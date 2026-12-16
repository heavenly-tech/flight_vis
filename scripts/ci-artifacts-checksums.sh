#!/bin/sh
# Write or verify SHA256SUMS under an artifact directory tree.
set -eu

mode="${1:-}"
root="${2:-}"

usage() {
	echo "usage: scripts/ci-artifacts-checksums.sh write|verify <artifact-dir>" >&2
	exit 2
}

case "$mode" in
write | verify) ;;
*) usage ;;
esac

[ -n "$root" ] && [ -d "$root" ] || usage

sumfile="$root/SHA256SUMS"

if [ "$mode" = "write" ]; then
	(
		cd "$root" || exit 1
		find . -type f ! -path './SHA256SUMS' -print | LC_ALL=C sort | while IFS= read -r f; do
			sha256sum "${f#./}"
		done
	) >"$sumfile"
	echo "ci-artifacts-checksums: wrote ${sumfile}"
	exit 0
fi

if [ ! -f "$sumfile" ]; then
	echo "ci-artifacts-checksums: missing ${sumfile}" >&2
	exit 1
fi
(
	cd "$root" || exit 1
	sha256sum -c SHA256SUMS
)
echo "ci-artifacts-checksums: verified ${sumfile}"
