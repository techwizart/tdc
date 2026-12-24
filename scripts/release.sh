#!/usr/bin/env bash
# release.sh VERSION [OUT_DIR]: packages for Linux and Windows (x86-64), the bridge, and checksums, made from the last commit.
# Needs rustup, zig and python3. Linux: a static program that runs on any distribution.
set -euo pipefail
cd "$(dirname "$0")/.."; repo=$PWD; version=${1:?give a version, such as 0.1.0-alpha.1}; out=$(realpath -m "${2:-target/release-$version}")
[ -z "$(git status --porcelain)" ] || echo "note: there are changes that are not committed; the packages do not have them" >&2
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir "$work/src"; git archive HEAD | tar -xf - -C "$work/src"; cd "$work/src"
export CARGO_TARGET_DIR="$repo/target/packages"
# No paths of this machine in the programs.
export RUSTFLAGS="--remap-path-prefix=$work/src=tdc --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$(rustc --print sysroot)=rust -C strip=symbols"
linux=x86_64-unknown-linux-musl
rustup target add $linux > /dev/null 2>&1
cargo build --release --locked --target $linux --bin tdl
scripts/build-windows.sh "$work/windows.zip" > /dev/null

# Licenses of the libraries that are part of the programs.
cargo metadata --locked --format-version 1 | python3 -I -c '
import json, pathlib, sys
for p in sorted((p for p in json.load(sys.stdin)["packages"] if p["source"]), key=lambda p: p["name"]):
    print("=" * 100, "%s %s, %s, %s" % (p["name"], p["version"], p["license"], p["repository"] or ""), sep="\n")
    for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")):
            print("-- " + f.name, f.read_text("utf-8", "replace").strip(), "", sep="\n")
' > "$work/THIRD-PARTY.txt"

rm -rf "$out"; mkdir -p "$out"
for system in linux windows; do
  name="tdl-$version-$system-x86_64"; at="$work/$system/$name"; mkdir -p "$at"
  cp -r schemas stdlib bridge examples skills editors docs LICENSE README.md "$at/"
  cp "$work/THIRD-PARTY.txt" "$at/"; echo "$version $(git -C "$repo" rev-parse HEAD)" > "$at/VERSION"
  if [ $system = linux ]; then
    cp "$CARGO_TARGET_DIR/$linux/release/tdl" "$at/"; tar -C "$work/linux" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
  else
    python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extract("tdl/tdl.exe", sys.argv[2])' "$work/windows.zip" "$work"
    cp "$work/tdl/tdl.exe" "$at/"
    python3 -I -c 'import sys, shutil; shutil.make_archive(sys.argv[1], "zip", sys.argv[2], sys.argv[3])' "$out/$name" "$work/windows" "$name"
  fi
done
python3 -I -c 'import sys, shutil; shutil.make_archive(sys.argv[1], "zip", ".", "bridge")' "$out/tdl-bridge-$(sed -n 's/^VERSION = "\(.*\)"/\1/p' bridge/__init__.py)"
cd "$out"; sha256sum ./* > "$work/sums"; mv "$work/sums" SHA256SUMS; ls -l
