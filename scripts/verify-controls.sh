#!/usr/bin/env bash
# One command for this part of the proof suite; see docs/VERIFICATION.md.
set -euo pipefail
exec python3 -I "$(dirname "$0")/../verification/run.py" controls "$@"
