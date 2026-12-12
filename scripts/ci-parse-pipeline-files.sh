#!/bin/sh
# Print Woodpecker CI_PIPELINE_FILES JSON array entries (one path per line).
# Exit 0 on success ([] prints nothing). Exit 2 on parse failure.
# Reads from $1 or CI_PIPELINE_FILES.
set -eu

if [ $# -ge 1 ]; then
	raw="$1"
else
	raw="${CI_PIPELINE_FILES:-}"
fi

trim() {
	printf '%s' "$1" | tr -d ' \t\r\n'
}

if [ -z "$raw" ]; then
	exit 2
fi

trimmed=$(trim "$raw")
if [ "$trimmed" = "[]" ]; then
	exit 0
fi

if [ "${CI_PARSE_PIPELINE_FILES_FORCE_AWK:-}" != 1 ] && command -v jq >/dev/null 2>&1; then
	if printf '%s' "$raw" | jq -e 'type == "array" and (length == 0 or all(.[]; type == "string"))' >/dev/null 2>&1; then
		printf '%s' "$raw" | jq -r '.[]'
		exit 0
	fi
	exit 2
fi

if [ "${CI_PARSE_PIPELINE_FILES_FORCE_AWK:-}" != 1 ] && command -v node >/dev/null 2>&1; then
	node - "$raw" <<'NODE'
const raw = process.argv[2];
let arr;
try {
  arr = JSON.parse(raw);
} catch {
  process.exit(2);
}
if (!Array.isArray(arr)) process.exit(2);
for (const e of arr) {
  if (typeof e !== "string") process.exit(2);
  process.stdout.write(e + "\n");
}
NODE
	exit $?
fi

# POSIX awk: JSON array of strings only (supports \" inside strings).
printf '%s' "$raw" | awk '
BEGIN { ok = 0; bad = 0 }
function die() { bad = 1; return }
{
  line = $0
  sub(/^[ \t\r\n]+/, "", line)
  sub(/[ \t\r\n]+$/, "", line)
  if (line == "[]") exit 0
  if (substr(line, 1, 1) != "[" || substr(line, length(line), 1) != "]") die()
  if (bad) exit
  line = substr(line, 2, length(line) - 2)
  i = 1
  n = length(line)
  while (i <= n && !bad) {
    while (i <= n && (c = substr(line, i, 1)) ~ /[ \t,]/) i++
    if (i > n) break
    if (substr(line, i, 1) != "\"") die()
    if (bad) break
    i++
    s = ""
    while (i <= n && !bad) {
      c = substr(line, i, 1)
      if (c == "\\") {
        i++
        if (i > n) die()
        esc = substr(line, i, 1)
        if (esc == "\"" || esc == "\\") s = s esc
        else if (esc == "n") s = s "\n"
        else if (esc == "t") s = s "\t"
        else s = s "\\" esc
        i++
        continue
      }
      if (c == "\"") {
        i++
        print s
        break
      }
      s = s c
      i++
    }
  }
  if (!bad) ok = 1
}
END {
  if (bad) exit 2
  if (!ok) exit 2
}
'
