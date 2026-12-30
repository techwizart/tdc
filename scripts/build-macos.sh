#!/usr/bin/env bash
# build-macos.sh OUT_DIR: tdl-arm64 and tdl-x86_64 for macOS 11 and later, from Linux. Needs zig and rustup.
# On a Mac itself plain `cargo build --release --locked` does the same with the usual Rust installation.
set -euo pipefail
cd "$(dirname "$0")/.."; out=$(realpath -m "${1:?give a directory}"); mkdir -p "$out"
bin=$(mktemp -d); trap 'rm -rf "$bin"' EXIT
# zig has the interfaces of the system libraries and signs what it links, without a name (ad hoc). An Apple processor starts nothing without that.
# So it also has to leave out the symbols itself: to strip afterwards breaks the signature.
export RUSTFLAGS="${RUSTFLAGS:-} -C strip=none"
for arch in aarch64 x86_64; do
  target=$arch-apple-darwin; rustup target add $target > /dev/null 2>&1
  cat > "$bin/zcc" <<P
#!/usr/bin/env python3
import os, sys
args, skip = [], False
for a in sys.argv[1:]:
    # zig knows the first two from its target, and nothing here uses the third.
    if skip or a.startswith("-mmacosx-version-min") or a == "-liconv":
        skip = False
    elif a == "-arch":
        skip = True
    else:
        args.append(a)
os.execvp("zig", ["zig", "cc", "-target", "$arch-macos.11.0", "-s", *args])
P
  chmod +x "$bin/zcc"
  linker=CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<< $target)_LINKER
  env "$linker=$bin/zcc" SDKROOT="$bin" cargo build --release --locked --target $target --bin tdl
  cp "${CARGO_TARGET_DIR:-target}/$target/release/tdl" "$out/tdl-${arch/aarch64/arm64}"
done
