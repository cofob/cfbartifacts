#!/usr/bin/env bash
# Run with a disposable S3 prefix and the example issuer.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
export CFBARTIFACTS_PUBLIC_URL=http://127.0.0.1:18083 CFBARTIFACTS_LISTEN=127.0.0.1:18083
export CFBARTIFACTS_HOME="$work/cli" CFBARTIFACTS_DATA_DIR="$work/index"
export CFBARTIFACTS_OWNER_SUB=owner CFBARTIFACTS_OIDC_ISSUER=http://127.0.0.1:9000
export CFBARTIFACTS_CONFIG="$work/test.toml"
touch "$CFBARTIFACTS_CONFIG"
export BINARY="${BINARY:-target/debug/cfbartifacts}"
SERVER="${SERVER_BINARY:-target/debug/cfbartifacts-server}"
pids=()
cleanup() {
  for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
  wait || true
  rm -rf "$work"
}
trap cleanup EXIT
if [[ "${CFBARTIFACTS_TEST_EXTERNAL:-0}" == 1 ]]; then
 : "${CFBARTIFACTS_S3_BUCKET:?Supply a disposable test bucket}"
 export CFBARTIFACTS_S3_PREFIX="cfbartifacts-test-$(date +%s)-$$"
 echo "External test objects will remain under $CFBARTIFACTS_S3_PREFIX/"
else
 export CFBARTIFACTS_S3_BUCKET=archive CFBARTIFACTS_S3_ENDPOINT=http://127.0.0.1:18084
 export CFBARTIFACTS_S3_ACCESS_KEY_ID=testaccess CFBARTIFACTS_S3_SECRET_ACCESS_KEY=testsecret CFBARTIFACTS_S3_PATH_STYLE=true
 mkdir -p "$work/bucket/archive"
 versitygw -p 127.0.0.1:18084 -a testaccess -s testsecret posix "$work/bucket" >"$work/s3.log" 2>&1 &
 pids+=("$!")
fi
target/debug/examples/mock_oidc &
pids+=("$!")
curl -fsS --retry 10 --retry-delay 1 --retry-connrefused "$CFBARTIFACTS_OIDC_ISSUER/.well-known/openid-configuration" >/dev/null
start() {
 "$SERVER" serve &
 server=$!
 pids+=("$server")
 for i in {1..120}; do
   for pid in "${pids[@]}"; do kill -0 "$pid"; done
   if curl -sf "$CFBARTIFACTS_PUBLIC_URL/health" >/dev/null; then return; fi
   sleep 0.5
 done
 exit 1
}
start
python3 tests/smoke.py
if [[ "${WEB_TEST:-0}" == 1 ]]; then node tests/web.cjs; fi
kill "$server"
wait "$server" || true
unset 'pids[-1]'
mv "$work/index" "$work/old-index"
start
"$BINARY" --json ls | python3 -c 'import json,sys; assert len(json.load(sys.stdin))>=3'
"$SERVER" --json verify
