#!/usr/bin/env bash
# All checks except the proofs (scripts/verify-all.sh). With names only these tests, without format and Clippy.
# usage: test.sh [NAME...]   test_cli.Everyday: of the bridge, as for `python -m unittest`. sync:: or any other part of a name: of the Rust tests
set -euo pipefail
cd "$(dirname "$0")/.."
if [ $# = 0 ]; then
  cargo fmt --check
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace
  exec scripts/bridge-test.sh
fi
rust=() bridge=()
for name in "$@"; do
  if [ -e "tests/bridge/${name%%.*}.py" ]; then bridge+=("$name"); else rust+=("$name"); fi
done
if [ ${#rust[@]} -gt 0 ]; then cargo test --locked --workspace -- "${rust[@]}"; fi
if [ ${#bridge[@]} -gt 0 ]; then scripts/bridge-test.sh "${bridge[@]}"; fi
