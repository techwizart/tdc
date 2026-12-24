#!/usr/bin/env bash
# Installs the pinned verifiers under .tools/ (or $TDL_TOOLS_DIR). The default rustup
# toolchain is never changed. `--check` only reports whether everything is in place.
set -euo pipefail

VERUS_VERSION=0.2026.12.13.c2ee748
VERUS_SHA256=89abcab3d7c28414c3f6b8a438e67a5d1f45d4432e67a6f565130be60d76e865
VERUS_TOOLCHAIN=1.100.1-x86_64-unknown-linux-gnu
KANI_VERSION=0.68.0
KANI_SHA256=32e2b484d73ede0bbf64a2cf0879c4259422497d8aec4ee67d448de9ae7843d3
KANI_TOOLCHAIN=nightly-2026-08-21-x86_64-unknown-linux-gnu
RUST_TOOLCHAIN=1.93.0-x86_64-unknown-linux-gnu

root="$(cd "$(dirname "$0")/.." && pwd)"
tools="${TDL_TOOLS_DIR:-$root/.tools}"
export KANI_HOME="$tools/kani/home"
unset RUSTUP_TOOLCHAIN

die() { echo "bootstrap: $*" >&2; exit 1; }
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "the pinned binaries are for x86_64 Linux"
# Output is captured before matching: `grep -q` would close the pipe early.
has_toolchain() { local l; l="$(rustup toolchain list)"; grep -qE "^$1( |$)" <<<"$l"; }
verus_ok() {
  local v; v="$("$tools/verus/verus-x86-linux/verus" --version 2>/dev/null)" || return 1
  grep -qF "$VERUS_VERSION" <<<"$v"
}
kani_ok() {
  local v; v="$("$tools/kani/bin/cargo-kani" --version 2>/dev/null)" || return 1
  grep -qF "Kani Rust Verifier $KANI_VERSION " <<<"$v" && [ -x "$KANI_HOME/kani-$KANI_VERSION/bin/cbmc" ]
}

check() {
  local bad=0
  for t in "$RUST_TOOLCHAIN" "$VERUS_TOOLCHAIN" "$KANI_TOOLCHAIN"; do
    has_toolchain "$t" || { echo "missing rust toolchain $t" >&2; bad=1; }
  done
  verus_ok || { echo "missing verus $VERUS_VERSION in $tools" >&2; bad=1; }
  kani_ok || { echo "missing kani $KANI_VERSION in $tools" >&2; bad=1; }
  return $bad
}

if [ "${1:-}" = --check ]; then
  check || die "run scripts/bootstrap-verifiers.sh"
  echo "verifiers: verus $VERUS_VERSION, kani $KANI_VERSION"
  exit 0
fi
[ $# -eq 0 ] || die "usage: $0 [--check]"

for c in rustup cargo curl sha256sum unzip python3; do command -v "$c" >/dev/null || die "$c is required"; done
mkdir -p "$tools"
work="$(mktemp -d "$tools/install.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fetch() { # url sha256 file
  curl -sSfL --retry 3 -o "$3" "$1"
  echo "$2  $3" | sha256sum --check --quiet || die "checksum mismatch for $1"
}

for t in "$RUST_TOOLCHAIN" "$VERUS_TOOLCHAIN"; do
  has_toolchain "$t" || rustup toolchain install "$t" --profile minimal --no-self-update
done
if ! verus_ok; then
  mkdir "$work/verus"
  fetch "https://github.com/verus-lang/verus/releases/download/release%2F$VERUS_VERSION/verus-$VERUS_VERSION-x86-linux.zip" \
    "$VERUS_SHA256" "$work/verus.zip"
  unzip -q "$work/verus.zip" -d "$work/verus"
  rm -rf "$tools/verus"
  mv "$work/verus" "$tools/verus"
fi
if ! kani_ok; then
  bundle="$work/kani-$KANI_VERSION-x86_64-unknown-linux-gnu.tar.gz"
  fetch "https://github.com/model-checking/kani/releases/download/kani-$KANI_VERSION/$(basename "$bundle")" "$KANI_SHA256" "$bundle"
  rm -rf "$tools/kani"
  cargo "+$RUST_TOOLCHAIN" install --quiet --locked kani-verifier --version "$KANI_VERSION" --root "$tools/kani"
  "$tools/kani/bin/cargo-kani" kani setup --use-local-bundle "$bundle"
fi
# Proof runs are offline: fetch the only crate dependency of the harness crate now.
cargo "+$RUST_TOOLCHAIN" fetch --locked --manifest-path "$root/verification/kani/Cargo.toml"
check || die "installation is incomplete"
echo "verifiers installed in $tools"
