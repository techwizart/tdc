#!/usr/bin/env bash
# build-windows.sh [OUT.zip]: tdl.exe for Windows (x86-64) from Linux, with catalogs and standard library. Needs zig and rustup.
# On Windows itself plain `cargo build --release --locked` does the same with the usual Rust installation.
set -euo pipefail
cd "$(dirname "$0")/.."; out=$(realpath -m "${1:-target/tdl-windows.zip}"); target=x86_64-pc-windows-gnu
rustup target add $target > /dev/null 2>&1
bin=$(mktemp -d); trap 'rm -rf "$bin"' EXIT
printf '#!/bin/sh\nexec zig dlltool "$@"\n' > "$bin/x86_64-w64-mingw32-dlltool"
cat > "$bin/zcc" <<'P'
#!/usr/bin/env python3
# Keep the name zcc: Rust chooses the kind of options from the name of the linker, and `link` means another one.
# zig brings its own start files and system libraries, so those of Rust are left out.
import os, sys
own = ("-lgcc_eh", "-lgcc", "-lgcc_s", "-nostartfiles", "-Wl,--disable-auto-image-base", "-lmsvcrt", "-lmingwex", "-lmingw32")
args = ["-lunwind" if a == "-l:libpthread.a" else a for a in sys.argv[1:] if a not in own and not a.endswith(("crt2.o", "rsbegin.o", "rsend.o")) and not a.startswith("-Wl,--large-address")]
os.execvp("zig", ["zig", "cc", "-target", "x86_64-windows-gnu", *args, "-lunwind"])
P
chmod +x "$bin"/*
PATH="$bin:$PATH" CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="$bin/zcc" cargo build --release --locked --target $target --bin tdl
mkdir "$bin/tdl"; cp "${CARGO_TARGET_DIR:-target}/$target/release/tdl.exe" "$bin/tdl/"; cp -r schemas stdlib "$bin/tdl/"
shift || true; for p in "$@"; do (cd "$p/.." && tar --exclude=.tdl --exclude=.agents --exclude=change.json --exclude=experiments -cf - "$(basename "$p")") | tar -xf - -C "$bin/tdl"; done
rm -f "$out"; (cd "$bin" && python3 -c "import shutil,sys; shutil.make_archive(sys.argv[1], 'zip', '.', 'tdl')" "${out%.zip}")
echo "$out"
