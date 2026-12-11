#!/bin/sh
# docker-image step always runs; skips build when inputs unchanged (PRs only).
set -eu

DOCKER_BUILD_PATHS="Dockerfile .dockerignore rust-toolchain.toml Cargo.lock package-lock.json server-rs/Cargo.toml"

docker_input_changed() {
	files="$1"
	for path in $DOCKER_BUILD_PATHS; do
		if printf '%s\n' "$files" | grep -qx "$path"; then
			return 0
		fi
	done
	return 1
}

should_build() {
	event="${CI_PIPELINE_EVENT:-}"
	case "$event" in
	manual) return 0 ;;
	push)
		branch="${CI_COMMIT_BRANCH:-}"
		if [ "$branch" = "main" ]; then
			return 0
		fi
		files=$(git diff --name-only HEAD~1..HEAD 2>/dev/null || true)
		if [ -n "$files" ] && docker_input_changed "$files"; then
			return 0
		fi
		return 1
		;;
	pull_request) ;;
	*)
		return 1 ;;
	esac

	files="${CI_COMMIT_FILES_CHANGED:-}"
	if [ -z "$files" ] && [ "$event" = "pull_request" ]; then
		base="${CI_COMMIT_TARGET:-main}"
		git fetch origin "$base" --depth=1 2>/dev/null || true
		files=$(git diff --name-only "origin/${base}...HEAD" 2>/dev/null || true)
	fi

	if [ -z "$files" ]; then
		echo "ci-docker-image: no changed-files list; building to be safe"
		return 0
	fi

	if docker_input_changed "$files"; then
		return 0
	fi

	return 1
}

if ! should_build; then
	echo "ci-docker-image: skipped (no docker build inputs changed)"
	exit 0
fi

docker build -t flight_vis:ci .
docker run --rm flight_vis:ci /app/flight_vis check-i18n