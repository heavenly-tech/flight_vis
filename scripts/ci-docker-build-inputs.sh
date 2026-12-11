#!/bin/sh
# Prefix/exact paths that invalidate `docker build` for flight_vis (Dockerfile COPY graph).
# Frontend: package.json, package-lock.json, then COPY . . (respects .dockerignore).
# Backend: server-rs/. Runtime image: dist/ + locales/*.json (via frontend build).
set -eu

docker_input_path_match() {
	rel="${1#./}"
	case "$rel" in
	Dockerfile | .dockerignore | package.json | package-lock.json | rust-toolchain.toml) return 0 ;;
	server-rs/*) return 0 ;;
	src/* | public/* | locales/* | scripts/* | branding/*) return 0 ;;
	vite.config.* | vitest.config.* | tsconfig*.json) return 0 ;;
	*.html) return 0 ;;
	esac
	return 1
}

# Return 0 if any path in Woodpecker CI_PIPELINE_FILES (JSON array) matches docker inputs.
# Return 1 if the list is present, parsed, non-empty, and has no matches.
# Return 0 (build) on unset/empty string, empty array, or parse failure.
docker_pipeline_files_touch_inputs() {
	raw="${1:-${CI_PIPELINE_FILES:-}}"
	if [ -z "$raw" ]; then
		return 0
	fi

	list=$(mktemp)
	trap 'rm -f "$list"' EXIT INT TERM HUP

	if ! sh "$(dirname "$0")/ci-parse-pipeline-files.sh" "$raw" >"$list"; then
		echo "ci-docker-build-inputs: CI_PIPELINE_FILES parse failed; defaulting to docker build" >&2
		return 0
	fi

	if [ ! -s "$list" ]; then
		return 0
	fi

	while IFS= read -r line || [ -n "$line" ]; do
		[ -z "$line" ] && continue
		if docker_input_path_match "$line"; then
			return 0
		fi
	done <"$list"
	return 1
}

# Return 0 when the docker-image step should run docker build + check-i18n.
docker_image_should_build() {
	event="${CI_PIPELINE_EVENT:-}"

	if [ "$event" = "manual" ]; then
		return 0
	fi
	if [ "$event" = "push" ] && [ "${CI_COMMIT_BRANCH:-}" = "main" ]; then
		return 0
	fi

	if docker_pipeline_files_touch_inputs "${CI_PIPELINE_FILES:-}"; then
		return 0
	fi
	return 1
}
