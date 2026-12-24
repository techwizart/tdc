"""Checks that the gate itself fails when a proof is removed, weakened or bypassed.

usage: python3 -I verification/selftest.py
Works on a temporary copy that holds only the K3 harnesses, so that it is quick.
"""
import json, os, pathlib, shutil, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]
ENV = os.environ | {"TDL_TOOLS_DIR": os.environ.get("TDL_TOOLS_DIR", str(ROOT / ".tools"))}


def edit(path, old, new):
    text = path.read_text()
    assert text.count(old) >= 1, (path, old)
    path.write_text(text.replace(old, new, 1))


def fresh(work):
    shutil.rmtree(work / "crates", ignore_errors=True)
    for d in ("crates/tdc-ir/src/kernel", "verification/kani/src"):
        shutil.rmtree(work / d, ignore_errors=True)
        shutil.copytree(ROOT / d, work / d)
    for f in ("crates/tdc-ir/src/lib.rs", "Cargo.toml", "verification/run.py", "verification/manifest.json",
              "verification/kani/Cargo.toml", "verification/kani/Cargo.lock"):
        shutil.copyfile(ROOT / f, work / f)
    lib = work / "verification/kani/src/lib.rs"
    for m in ("k1_slice", "k2_edits", "k4_authz", "k5_journal", "k6_temporal", "k7_identity", "k8_fuse", "k9_cook", "k10_own"):
        edit(lib, f"#[cfg(kani)]\nmod {m};\n", "")
    manifest = json.loads((work / "verification/manifest.json").read_text())
    manifest["proofs"] = [p for p in manifest["proofs"] if p["tool"] == "verus" or p["id"] == "K3"]
    (work / "verification/manifest.json").write_text(json.dumps(manifest))


K3 = "verification/kani/src/k3_merge.rs"
CASES = [
    ("unchanged copy", "verus", None, None),
    ("unchanged copy", "kani", None, None),
    ("theorem removed", "verus", lambda w: edit(w / "crates/tdc-ir/src/kernel/edits.rs", "pub proof fn sorted_edits_are_unique", "pub proof fn renamed"), "not proved"),
    ("assume(false) inserted", "verus", lambda w: edit(w / "crates/tdc-ir/src/kernel/merge.rs", "    let author_changed", "    proof { assume(false); }\n    let author_changed"), "unproved step"),
    ("body skipped", "verus", lambda w: edit(w / "crates/tdc-ir/src/kernel/merge.rs", "pub fn merge_field", "#[verifier::external_body]\npub fn merge_field"), "verifier override"),
    ("code only for the verifier", "verus", lambda w: edit(w / "crates/tdc-ir/src/kernel/merge.rs", "pub fn merge_field", "#[cfg(verus_keep_ghost)]\npub fn merge_field"), "conditional compilation"),
    ("harness removed", "kani", lambda w: edit(w / K3, "#[kani::proof]\nfn k3_independent_slots_merge", "#[allow(dead_code)]\nfn k3_independent_slots_merge"), "harness set differs"),
    ("harness not listed", "kani", lambda w: edit(w / K3, "#[kani::proof]", "#[kani::proof]\nfn k3_extra() {}\n\n#[kani::proof]"), "harness set differs"),
    ("premise unreachable", "kani", lambda w: edit(w / K3, "    let r = resolve_field(&plain(b, a, l));", "    kani::assume(a == b);\n    let r = resolve_field(&plain(b, a, l));"), "k3_one_sided_identical_divergent"),
    ("tools missing", "kani", "no tools", "missing"),
]


def main():
    work = pathlib.Path(tempfile.mkdtemp(prefix="tdl-gate-"))
    bad = 0
    try:
        for name, tool, change, expected in CASES:
            fresh(work)
            env = ENV
            if change == "no tools":
                env = ENV | {"TDL_TOOLS_DIR": str(work / "none")}
            elif change:
                change(work)
            p = subprocess.run([sys.executable, "-I", work / "verification/run.py", tool], env=env, capture_output=True, text=True)
            good = p.returncode == 0 if expected is None else p.returncode != 0 and expected in p.stderr
            bad += not good
            print(f"{'ok  ' if good else 'FAIL'} {tool}: {name}" + ("" if good else f"\n{p.stdout[-300:]}{p.stderr[-900:]}"), flush=True)
    finally:
        shutil.rmtree(work)
    sys.exit(f"{bad} gate checks failed" if bad else 0)


main()
