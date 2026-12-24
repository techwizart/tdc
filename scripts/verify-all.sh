#!/usr/bin/env bash
# Combined proof gate: gate self-test, Verus, Kani, negative controls, summary. Stops at the first failure.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
"$here/bootstrap-verifiers.sh" --check
python3 -I "$here/../verification/selftest.py"
"$here/verify-verus.sh"
"$here/verify-kani.sh"
"$here/verify-controls.sh"
python3 -I "$here/../verification/run.py" summary
