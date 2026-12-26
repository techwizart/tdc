#!/usr/bin/env bash
# The production bridge in a stand-in for TouchDesigner, driven by the real `tdl` over HTTP. No TouchDesigner involved.
# Runs on loopback, then on a private LAN address inside an isolated network namespace when the system permits it.
# usage: bridge-test.sh [NAME...]   Only these, on loopback: modules, classes or tests, named as for `python -m unittest`
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --quiet
TDL_BIN="$(realpath "${CARGO_TARGET_DIR:-target}")/debug/tdl"; export TDL_BIN
if [ -n "${PYTHON:-}" ]; then py="$PYTHON"
elif command -v uv >/dev/null; then py=$(uv python find 3.11 2>/dev/null || { uv python install 3.11 >&2; uv python find 3.11; })
else py=$(command -v python3.11 || command -v python3); fi
echo "python: $("$py" --version), the version inside TouchDesigner is 3.11"
"$py" -I tools/bridge/check_package.py modules bridge
tdi=bundles/windows/TD_2025.33550/tdi
if [ -d "$tdi" ]; then "$py" -I tools/bridge/check_api.py bridge "$tdi"; else echo "NOT RUN: interface check (no $tdi)"; fi
# Every tests/bridge/test_*.py runs. Those that check_package.py does not name in LOOPBACK, also a new one, run on both addresses.
all=$("$py" -I tools/bridge/check_package.py tests tests/bridge)
both=$("$py" -I tools/bridge/check_package.py tests tests/bridge both)
cd tests/bridge
logs=$(mktemp -d); trap 'rm -rf "$logs"' EXIT
export py logs

# Runs every test of these modules in a process of its own, as many at once as there are processors. A test that did not say OK failed, whatever
# happened to its process, and its whole output follows at the end.
run() { # label names...
  local label=$1 tests t bad=0; shift; mkdir "$logs/$label"
  tests=$("$py" -B names.py "$@")
  # shellcheck disable=SC2016 # the inner shell expands it
  printf '%s\n' "$tests" | at="$logs/$label" xargs -P "$(getconf _NPROCESSORS_ONLN)" -n 1 sh -c '"$py" -B -m unittest "$1" > "$at/$1" 2>&1 || echo "FAILED $1"' -
  for t in $tests; do
    grep -q '^OK' "$logs/$label/$t" || { bad=$((bad + 1)); echo "=== $t"; cat "$logs/$label/$t"; }
  done
  echo "$label: $(wc -w <<<"$tests") tests, $bad failed, $({ grep -l '^OK (skipped' "$logs/$label"/* || true; } | wc -l) skipped"
  [ "$bad" = 0 ]
}
export -f run

if [ $# -gt 0 ]; then run loopback "$@"; exit; fi
echo "test modules: $all"
# shellcheck disable=SC2086 # names of modules
run loopback $all
paths="loopback"
lan=192.168.77.1
if unshare -rn sh -c "ip link set lo up && ip addr add $lan/24 dev lo" 2>/dev/null; then
  echo "test modules on $lan: $both"
  unshare -rn bash -euo pipefail -c "ip link set lo up && ip addr add $lan/24 dev lo && export TDL_TEST_ADDRESS=$lan && run private $both"
  paths="$paths, private address $lan in an isolated network namespace"
else
  echo "NOT RUN: private address (this system does not permit unprivileged network namespaces)"
fi
echo "PASS. HTTP paths that ran: $paths. The host was a stand-in, not TouchDesigner."
