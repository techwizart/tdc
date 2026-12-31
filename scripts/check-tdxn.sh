#!/usr/bin/env bash
# Validates generated TDXN with a checker that shares no code with the compiler
# (Python jsonschema). Without arguments it builds the bundled examples first.
# `--provision` only downloads the pinned Python packages.
# usage: check-tdxn.sh [--provision | DOCUMENT...]
set -euo pipefail
files=()
for f in "$@"; do
  # Paths are relative to the caller, not to the repository.
  if [ "$f" = --provision ]; then files+=("$f"); else files+=("$(realpath -- "$f")"); fi
done
set -- ${files[@]+"${files[@]}"}
cd "$(dirname "$0")/.."
uv=(uv run --no-project --with jsonschema==4.25.1 --with pyyaml==6.0.3)
if [ "${1:-}" = --provision ]; then
  exec "${uv[@]}" python -I -c 'import jsonschema, yaml'
fi
if [ $# -eq 0 ]; then
  out="$(mktemp -d)"
  trap 'rm -rf "$out"' EXIT
  cargo build --quiet --bin tdl
  sed 's/:gain 2\.0/:gain 3.0/' examples/offline/stage.tdl > "$out/stage_after.tdl"
  tdl="${CARGO_TARGET_DIR:-target}/debug/tdl"
  "$tdl" build examples/offline/stage.tdl --target stage --catalog 2025.33550-windows --adapters stage-a --emit tdxn > "$out/stage.tdxn"
  "$tdl" build "$out/stage_after.tdl" --target stage --catalog 2025.33550-windows --adapters stage-a --emit tdxn > "$out/stage_after.tdxn"
  set -- "$out/stage.tdxn" "$out/stage_after.tdxn"
fi
check=("${uv[@]}" --offline python -I tools/check_tdxn.py)
# A checker that accepts everything proves nothing, so it must reject broken documents first.
"${check[@]}" --self-test schemas/tdxn/tdxn.schema.yaml
"${check[@]}" schemas/tdxn/tdxn.schema.yaml "$@"
