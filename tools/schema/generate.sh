#!/usr/bin/env bash
# Makes a catalog of this repository again: `tdl schema generate` for a read-only bundle with the files of an installed TouchDesigner, and two
# checks that only this repository needs. The sums of the bundle have to be right, and the older extraction in it is a reference: no declared
# field, page, style, hint or menu of it may get lost. For your own installation `tdl schema generate --install DIR` alone is enough.
# usage: generate.sh [BUNDLE_DIR [OUTPUT_DIR]]     default bundle: Windows
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
bundle=$(cd "${1:-${TD_BUNDLE:-$repo/bundles/windows/TD_2025.33550}}" && pwd)
out=$(cd "${2:-$repo/schemas}" && pwd)
( cd "$bundle" && sha256sum --check --quiet SHA256SUMS ) >&2
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
target=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["build"])' "$bundle/reference/schema.json")
cargo run --quiet --locked --manifest-path "$repo/Cargo.toml" -- --schemas "$repo/schemas" \
  schema generate --install "$bundle" --build "${target%% *}" --platform "${target#* }" --out "$work" --raw "$work/raw" >&2
python3 -I "$repo/tools/schema/compare.py" "$bundle/reference/schema.json" "$(ls "$work"/td-*.json | grep -v '\.help\.json$')" >&2
for f in "$work"/td-*.json; do install -m 644 "$f" "$out/"; echo "$out/$(basename "$f")"; done
# The cook contracts quote the help of the Windows bundle. They are written only next to the default catalog.
if [ -z "${1:-}" ] && [ -z "${2:-}" ]; then
  python3 -I "$repo/tools/schema/gen_cook.py" "$bundle" "$repo/schemas/td-2025.33550-windows.json" "$repo/schemas/cook/offline.json" >&2
fi
