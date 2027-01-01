#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
ctx=$(mktemp -d)
trap 'rm -rf "$ctx"' EXIT
mkdir -p "$ctx/data"
touch "$ctx/data/.keep"
for pair in x86_64:amd64 aarch64:arm64; do
  bin=target/${pair%:*}-unknown-linux-musl/release/cfbartifacts-server
  if [[ -f "$bin" ]]; then mkdir "$ctx/${pair#*:}" && cp "$bin" "$ctx/${pair#*:}/"; fi
done
docker buildx build -f Dockerfile "$@" "$ctx"
