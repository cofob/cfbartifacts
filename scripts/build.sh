#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
(cd web && npm ci && npm run check && npm run build)
targets=("$@")
if (( ! $# )); then targets=(x86_64-unknown-linux-musl aarch64-unknown-linux-musl); fi
cargo zigbuild --release --locked "${targets[@]/#/--target=}"
