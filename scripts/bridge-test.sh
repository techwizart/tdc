#!/usr/bin/env bash
# The production bridge in a stand-in for TouchDesigner, driven by the real `tdl` over HTTP. No TouchDesigner involved.
# Runs on loopback, then on a private LAN address inside an isolated network namespace when the system permits it.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --quiet
TDL_BIN="$(realpath "${CARGO_TARGET_DIR:-target}")/debug/tdl"; export TDL_BIN
if [ -n "${PYTHON:-}" ]; then py="$PYTHON"
elif command -v uv >/dev/null; then py=$(uv python find 3.11 2>/dev/null || { uv python install 3.11 >&2; uv python find 3.11; })
else py=$(command -v python3.11 || command -v python3); fi
echo "python: $("$py" --version), the version inside TouchDesigner is 3.11"
tdi=bundles/windows/TD_2025.33550/tdi
if [ -d "$tdi" ]; then "$py" -I tools/bridge/check_api.py bridge "$tdi"; else echo "NOT RUN: interface check (no $tdi)"; fi
cd tests/bridge
"$py" -B -m unittest test_host test_cli test_panel test_tox test_round test_conformance
paths="loopback"
lan=192.168.77.1
if unshare -rn sh -c "ip link set lo up && ip addr add $lan/24 dev lo" 2>/dev/null; then
  unshare -rn sh -c "ip link set lo up && ip addr add $lan/24 dev lo && TDL_TEST_ADDRESS=$lan exec '$py' -B -m unittest test_host test_cli"
  paths="$paths, private address $lan in an isolated network namespace"
else
  echo "NOT RUN: private address (this system does not permit unprivileged network namespaces)"
fi
echo "PASS. HTTP paths that ran: $paths. The host was a stand-in, not TouchDesigner."
