#!/usr/bin/env bash
# One-command check after the setup of docs/BRIDGE.md. Needs an empty sandbox. Leaves three operators in it.
# Usage: scripts/bridge-smoke.sh [PROJECT_DIRECTORY]
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
exec python3 "$root/scripts/windows-conformance.py" --smoke --project "${1:-$root/examples/touchdesigner}" --report "${TDL_REPORT:-smoke-report.json}"
