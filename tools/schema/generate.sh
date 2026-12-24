#!/usr/bin/env bash
# Regenerates the extractor output from a read-only bundle, compares it with the reference of that bundle and
# imports it as a catalog. Build and platform come from the bundle and name the result, `td-KEY.json`.
# Never imports tdi/ and never writes into the bundle.
# usage: generate.sh [BUNDLE_DIR [OUTPUT_DIR]]     default bundle: Windows
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
bundle=$(cd "${1:-${TD_BUNDLE:-$repo/bundles/windows/TD_2025.33550}}" && pwd)
out=$(cd "${2:-$repo/schemas}" && pwd)
( cd "$bundle" && sha256sum --check --quiet SHA256SUMS ) >&2
code=$(mktemp -d); work=$(mktemp -d); trap 'rm -rf "$code" "$work"' EXIT
cp "$bundle"/reference/{extract,local,patterns}.py "$code/"
cp "$bundle/reference/approved.json" "$work/"
# -I keeps the working directory off the module path; only the copied scripts are importable.
( cd "$work" && python3 -I -c 'import sys,runpy; c=sys.argv.pop(1); sys.path.insert(0,c); sys.argv[0]=c+"/local.py"; runpy.run_path(sys.argv[0], run_name="__main__")' \
    "$code" "$bundle/tdi" "$bundle/Config/TDParameterHelp.json" "$bundle/OfflineHelp/https.docs.derivative.ca" ) >&2
if cmp "$work/schema.json" "$bundle/reference/schema.json"; then echo "extractor output: byte-identical to reference" >&2
else echo "MISMATCH: extractor output differs from reference/schema.json" >&2; exit 1; fi
cargo run --quiet --manifest-path "$repo/Cargo.toml" -- schema import "$work/schema.json" --out "$out"
# The cook contracts quote the help of the Windows bundle. They are written only next to the default catalog.
if [ -z "${1:-}" ] && [ -z "${2:-}" ]; then
  python3 -I "$repo/tools/schema/gen_cook.py" "$bundle" "$repo/schemas/td-2025.33550-windows.json" "$repo/schemas/cook/offline.json" >&2
fi
