#!/usr/bin/env bash
# release.sh VERSION [OUT_DIR]: packages for Linux, Windows (both x86-64) and macOS, the schemas, the bridge, the changelog and checksums, made from the last commit.
# `tox/tdl_bridge.tox`, which Git ignores, is added if it is there. Only TouchDesigner can make it: `install.export_tox`, see docs/BRIDGE.md.
# Needs rustup, zig and python3. Linux: a static program that runs on any distribution.
set -euo pipefail
cd "$(dirname "$0")/.."; repo=$PWD; version=${1:?give a version, such as 0.2.0}; out=$(realpath -m "${2:-target/release-$version}")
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
scripts/build-macos.sh "$work/programs"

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
for system in linux windows macos; do
  name="tdl-$version-$system"; [ $system = macos ] || name="$name-x86_64"; at="$work/$system/$name"; mkdir -p "$at"
  cp -r schemas stdlib bridge examples agents editors docs LICENSE README.md CHANGELOG.md "$at/"
  cp "$work/THIRD-PARTY.txt" "$at/"; echo "$version $(git -C "$repo" rev-parse HEAD)" > "$at/VERSION"
  if [ $system = linux ]; then
    cp "$CARGO_TARGET_DIR/$linux/release/tdl" "$at/"; tar -C "$work/linux" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
  elif [ $system = macos ]; then
    cp "$work"/programs/* scripts/macos/* "$at/"; [ ! -f "$repo/tox/tdl_bridge.tox" ] || cp "$repo/tox/tdl_bridge.tox" "$at/"
    tar -C "$work/macos" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
  else
    python3 -I -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extract("tdl/tdl.exe", sys.argv[2])' "$work/windows.zip" "$work"
    cp "$work/tdl/tdl.exe" "$at/"
    python3 -I -c 'import sys, shutil; shutil.make_archive(sys.argv[1], "zip", sys.argv[2], sys.argv[3])' "$out/$name" "$work/windows" "$name"
  fi
done
bridge="$out/tdl-bridge-$(sed -n 's/^VERSION = "\(.*\)"/\1/p' bridge/__init__.py)"
python3 -I -c 'import sys, shutil; shutil.make_archive(sys.argv[1], "zip", ".", "bridge")' "$bridge"
python3 -I -c 'import sys, shutil; shutil.make_archive(sys.argv[1], "zip", ".", "schemas")' "$out/tdl-$version-schemas"
cp CHANGELOG.md "$out/"
if [ -f "$repo/tox/tdl_bridge.tox" ]; then cp "$repo/tox/tdl_bridge.tox" "$bridge.tox"; else echo "note: no tox/tdl_bridge.tox, so the bridge is only there as a zip" >&2; fi
cd "$out"; sha256sum ./* > "$work/sums"; mv "$work/sums" SHA256SUMS; ls -l
