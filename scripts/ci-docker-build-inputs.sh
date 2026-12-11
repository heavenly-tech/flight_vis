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

docker_inputs_changed() {
	files="$1"
	_old=$IFS
	IFS='
'
	for line in $files; do
		IFS=$_old
		[ -z "$line" ] && continue
		if docker_input_path_match "$line"; then
			return 0
		fi
	done
	IFS=$_old
	return 1
}