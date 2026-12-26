"""Runs the proof suites and writes machine-readable results.

usage: python3 -I verification/run.py {audit|kani|verus|controls|summary} [CONTROL...]

Every deviation is a failure: missing or wrong tool, timeout, unlisted or missing proof,
unsatisfied cover, unreachable harness, negative control that is not refuted.

The results are part of the repository and say only what was proved, so a run of the same sources writes the
same bytes. How long the last run took is in `results/times.log`, which stays on this computer.
"""
import hashlib, json, os, pathlib, re, shutil, signal, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).resolve().parents[1]
KERNEL = ROOT / "crates/tdc-ir/src/kernel"
CRATE = ROOT / "verification/kani"
RESULTS = ROOT / "verification/results"
TOOLS = pathlib.Path(os.environ.get("TDL_TOOLS_DIR", ROOT / ".tools"))
KANI = TOOLS / "kani/bin/cargo-kani"
VERUS = TOOLS / "verus/verus-x86-linux/verus"
MANIFEST = json.loads((ROOT / "verification/manifest.json").read_text())
LIMITS = MANIFEST["timeouts_s"]
# Variables that would replace the pinned toolchain or solver.
ENV = {k: v for k, v in os.environ.items() if k not in ("RUSTUP_TOOLCHAIN", "VERUS_Z3_PATH", "RUSTFLAGS")}
ENV |= {"KANI_HOME": str(TOOLS / "kani/home"), "CARGO_NET_OFFLINE": "true"}


class Failure(Exception):
    pass


def need(condition, message):
    if not condition:
        raise Failure(message)


def run(command, cwd=ROOT, timeout=None, env=ENV):
    """Output and exit code; the whole process group dies on timeout or cancellation."""
    p = subprocess.Popen([str(c) for c in command], cwd=cwd, env=env, stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        out, err = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, 9)
        p.communicate()
        raise Failure(f"timeout after {timeout} s: {' '.join(map(str, command))}")
    except BaseException:
        os.killpg(p.pid, 9)
        raise
    return p.returncode, out, err


def show(command):
    return " ".join(str(c).replace(str(ROOT) + "/", "") for c in command)


def write(name, data):
    RESULTS.mkdir(parents=True, exist_ok=True)
    (RESULTS / name).write_text(json.dumps(data, indent=1, ensure_ascii=False) + "\n")


def note_times(times):
    """Seconds by part, proof, harness, function or control."""
    RESULTS.mkdir(parents=True, exist_ok=True)
    f = RESULTS / "times.log"
    known = json.loads(f.read_text()) if f.is_file() else {}
    f.write_text(json.dumps(known | {k: round(v, 3) for k, v in times.items()}, indent=1, sort_keys=True) + "\n")
    return known | times


def inputs():
    """Digest of everything that the results are about: the kernel, the harnesses and the manifest."""
    files = [*KERNEL.rglob("*.rs"), *(CRATE / "src").glob("*.rs"), ROOT / "verification/manifest.json"]
    h = hashlib.sha256()
    for f in sorted(files):
        h.update(f"{f.relative_to(ROOT).as_posix()}\0{hashlib.sha256(f.read_bytes()).hexdigest()}\n".encode())
    return h.hexdigest()


def proofs(tool):
    return [p for p in MANIFEST["proofs"] if p["tool"] == tool]


def stripped(text):
    """Source without comments and string contents."""
    return re.sub(r'//[^\n]*|"(?:\\.|[^"\\])*"', "", text)


# Wider than `--no-cheating`, which accepts axioms, `vstd::pervasive::assume` and foreign functions.
FORBIDDEN = {
    "unproved step": r"\badmit\b|\bassume(?:_\w+)?\b|\baxiom\b|\buninterp\b|\bpervasive\b",
    "skipped body or verifier override": r"\bextern(?:al\w*)?\b|\bverifier\b|\btrusted\b|\bunimplemented\s*!|\btodo\s*!",
    "conditional compilation": r"\bcfg(?:_attr)?\b|\bmacro_rules\b|\binclude\s*!|#\s*\[\s*path",
    "unsafe code": r"\bunsafe\b",
    # Inside a proof block these steer the verified loop but vanish from the compiled one.
    "loop jump": r"\bbreak\b|\bcontinue\b",
}


def audit():
    """The verified text is the production text, and it contains no escape hatch."""
    found = []
    files = sorted(KERNEL.rglob("*.rs"))
    listed = set(re.findall(r"^pub mod (\w+);", (KERNEL / "mod.rs").read_text(), re.M))
    if {f.stem for f in files} - {"mod"} != listed:
        found.append("crates/tdc-ir/src/kernel: files and module list differ")
    for f in files:
        code = stripped(f.read_text())
        # Hides a definition from the solver until a proof reveals it. It can make a proof fail, never succeed.
        plain = code.replace("#[verifier::opaque]", "")
        for what, pattern in FORBIDDEN.items():
            for m in re.finditer(pattern, plain):
                found.append(f"{f.relative_to(ROOT)}: {what}: {m.group(0)}")
        if f.name not in ("mod.rs", "slice.rs", "identity.rs", "fuse.rs", "own.rs"):
            head, _, rest = code.partition("verus! {")
            tail = rest[rest.rindex("}") + 1:]
            if head.replace("use vstd::prelude::*;", "").strip() or tail.strip():
                found.append(f"{f.relative_to(ROOT)}: code outside verus!")
    lib = stripped((ROOT / "crates/tdc-ir/src/lib.rs").read_text())
    if not re.search(r"^pub mod kernel;", lib, re.M) or re.search(r"#\[[^\]]*\]\s*pub mod kernel;", lib):
        found.append("crates/tdc-ir/src/lib.rs: kernel is not included unconditionally")
    harness = (CRATE / "src/lib.rs").read_text()
    if '#[path = "../../../crates/tdc-ir/src/kernel/mod.rs"]\npub mod kernel;' not in harness:
        found.append("verification/kani: the production kernel is not the verified one")
    for f in sorted((CRATE / "src").glob("*.rs")):
        for m in re.finditer(r"kani::(?:stub\w*|should_panic|proof_for_contract|loop_\w+)", stripped(f.read_text())):
            found.append(f"{f.relative_to(ROOT)}: {m.group(0)}")
    for manifest in (ROOT / "Cargo.toml", CRATE / "Cargo.toml"):
        if f'vstd = "={MANIFEST["versions"]["vstd"]}"' not in manifest.read_text():
            found.append(f"{manifest.relative_to(ROOT)}: vstd is not pinned to the manifest version")
    need(not found, "audit: " + "; ".join(found))
    return {"kernel_files": [str(f.relative_to(ROOT)) for f in files], "outcome": "pass",
            "not_verified_by_verus": ["crates/tdc-ir/src/kernel/slice.rs (K1 only)", "crates/tdc-ir/src/kernel/identity.rs (K7 only)",
                                      "crates/tdc-ir/src/kernel/fuse.rs (K8 only)", "crates/tdc-ir/src/kernel/own.rs (K10 only)"]}


def kani_version():
    need(KANI.is_file(), f"missing {KANI}; run scripts/bootstrap-verifiers.sh")
    code, out, err = run([KANI, "--version"], timeout=60)
    found = re.search(r"^Kani Rust Verifier (\d\S*)", out + err, re.M)
    version = found.group(1) if code == 0 and found else "?"
    need(version == MANIFEST["versions"]["kani"], f"kani {version}, expected {MANIFEST['versions']['kani']}")
    return version


def verus_version():
    need(VERUS.is_file(), f"missing {VERUS}; run scripts/bootstrap-verifiers.sh")
    code, out, err = run([VERUS, "--version", "--output-json"], timeout=60)
    need(code == 0, "verus does not start: " + (out + err).strip()[:300])
    version = json.loads(out)["verus"]["version"]
    need(version == MANIFEST["versions"]["verus"], f"verus {version}, expected {MANIFEST['versions']['verus']}")
    return version


def kani_command(target, export, harnesses=(), jobs=None, limit=None, playback=False):
    c = [KANI, "kani", "--target-dir", target, "-Z", "unstable-options",
         "--harness-timeout", f"{limit or LIMITS['kani_harness']}s", "--export-json", export]
    for h in harnesses:
        c += ["--exact", "--harness", h] if h == harnesses[0] else ["--harness", h]
    if jobs:
        c += ["-j", str(jobs), "--output-format", "terse"]
    if playback:
        c += ["-Z", "concrete-playback", "--concrete-playback", "print"]
    return c


def kani():
    version = kani_version()
    RESULTS.mkdir(parents=True, exist_ok=True)
    export = RESULTS / "kani.raw.log"
    export.unlink(missing_ok=True)
    command = kani_command(CRATE / "target", export, jobs=MANIFEST["kani_jobs"])
    begin = time.monotonic()
    code, out, err = run(command, cwd=CRATE, timeout=4 * LIMITS["kani_harness"])
    elapsed = time.monotonic() - begin
    (RESULTS / "kani.log").write_text(out + err)
    need(export.is_file(), f"kani produced no result, exit {code}: {err[-800:]}")
    data = json.loads(export.read_text())
    need(data["tools"]["cbmc"].startswith(MANIFEST["versions"]["cbmc"]), "unexpected cbmc " + data["tools"]["cbmc"])
    results = {r["harness_id"]: r for r in data["verification_results"]["results"]}
    details = {p["harness_id"]: p["property_details"] for p in data["property_details"]}
    failures = [] if code == 0 else [f"kani exit code {code}"]
    expected = {h["name"] for p in proofs("kani") for h in p["harnesses"]}
    if set(results) != expected:
        failures.append(f"harness set differs: missing {sorted(expected - set(results))}, unlisted {sorted(set(results) - expected)}")
    report, times = [], {"kani": elapsed}
    for p in proofs("kani"):
        rows, good = [], True
        for h in p["harnesses"]:
            r, d = results.get(h["name"]), details.get(h["name"], {})
            unwinding = [c for c in (r or {}).get("checks", []) if c.get("category") == "unwind"]
            ok = (r is not None and r["status"] == "Success" and int(d["failed"]) == 0
                  and int(d["undetermined"]) == 0 and int(d["solver_error"]) == 0
                  and int(d["unsatisfiable"]) == 0 and int(d["uncovered"]) == 0
                  and int(d["satisfied"]) == h["covers"]
                  # A solver that dies while writing its results can look successful (kani#4905).
                  and int(d["total_properties"]) >= h["min_properties"]
                  and all(c["status"] in ("Success", "Unreachable") for c in unwinding))
            if not ok:
                failures.append(f"{h['name']}: {(r or {}).get('status', 'missing')} {d}")
            good &= ok
            rows.append({"harness": h["name"], "outcome": "verified" if ok else "failed", "unwind": h["unwind"],
                         "unwinding_assertions": len(unwinding), "covers_satisfied": int(d.get("satisfied", 0)),
                         "covers_expected": h["covers"], "properties": int(d.get("total_properties", 0))})
            times[h["name"]] = int((r or {}).get("duration_ms", 0)) / 1000
        report.append({"id": p["id"], "production_symbols": p["symbols"], "statement": p["statement"],
                       "bounds": p["scope"], "outcome": "verified" if good else "failed",
                       "counterexample": None if good else "verification/results/kani.log", "harnesses": rows})
        times[p["id"]] = sum(times[r["harness"]] for r in rows)
    note_times(times)
    write("kani.json", {"tool": "kani", "version": version, "cbmc": data["tools"]["cbmc"], "rustc": data["tools"]["rustc"],
                        "command": "scripts/verify-kani.sh", "tool_command": show(command), "kind": "bounded exhaustive",
                        "inputs": inputs(), "outcome": "fail" if failures else "pass", "failures": failures, "proofs": report})
    need(not failures, "; ".join(failures))
    print(f"kani: {len(results)} harnesses verified in {elapsed:.0f} s")


def verus_command(entry):
    return [VERUS, "--crate-type=lib", "--edition=2024", "--no-cheating", "--triggers-mode", "silent",
            "--output-json", "--time-expanded", entry]


def verus_run(entry):
    code, out, err = run(verus_command(entry), timeout=LIMITS["verus"])
    try:
        data = json.loads(out)
    except json.JSONDecodeError:
        raise Failure(f"verus produced no result, exit {code}: {err[-800:]}")
    functions = {}
    for module in data.get("times-ms", {}).get("smt", {}).get("smt-run-module-times", []):
        for f in module["function-breakdown"]:
            old = functions.get(f["def-path"], {"success": True, "time-micros": 0})
            functions[f["def-path"]] = {"success": old["success"] and f["success"],
                                        "time-micros": old["time-micros"] + f["time-micros"]}
    return code, data["verification-results"], functions, err


def verus():
    checked = audit()
    version = verus_version()
    begin = time.monotonic()
    code, result, functions, err = verus_run(KERNEL / "mod.rs")
    elapsed = time.monotonic() - begin
    failures = [] if code == 0 and result["success"] else [f"verus exit code {code}: {err[-800:]}"]
    if result.get("errors") != 0 or not result.get("is-verifying-entire-crate"):
        failures.append(f"incomplete verification: {result}")
    if result.get("verified") != MANIFEST["verus_verified_total"]:
        failures.append(f"{result.get('verified')} obligations verified, manifest lists {MANIFEST['verus_verified_total']}")
    report, times = [], {"verus": elapsed}
    for p in proofs("verus"):
        rows = [{"function": f, "outcome": "verified" if functions.get(f, {}).get("success") else "missing or failed"} for f in p["functions"]]
        times |= {f: functions.get(f, {}).get("time-micros", 0) / 1e6 for f in p["functions"]}
        times[p["id"]] = sum(times[f] for f in p["functions"])
        bad = [r["function"] for r in rows if r["outcome"] != "verified"]
        failures += [f"{p['id']}: {b} is not proved" for b in bad]
        report.append({"id": p["id"], "production_symbols": p["symbols"], "statement": p["statement"], "bounds": None,
                       "scope": p["scope"], "outcome": "failed" if bad else "verified", "counterexample": None, "functions": rows})
    note_times(times)
    write("verus.json", {"tool": "verus", "version": version, "command": "scripts/verify-verus.sh",
                         "tool_command": show(verus_command(KERNEL / "mod.rs")), "kind": "general theorem",
                         "inputs": inputs(), "verified": result.get("verified"), "errors": result.get("errors"),
                         "audit": checked, "outcome": "fail" if failures else "pass", "failures": failures, "proofs": report})
    need(not failures, "; ".join(failures))
    print(f"verus: {result['verified']} obligations verified, 0 errors, audit clean")


def cargo_test(crate, target, *names):
    return run(["cargo", f"+{MANIFEST['versions']['rust']}", "test", "--offline", "--lib", "--manifest-path", crate / "Cargo.toml",
                "--target-dir", target, "--", *names], timeout=600)


def playback(c, work, crate):
    """Concrete inputs for a refutation, or None. Kani disables formula slicing here, so the time is limited;
    the verdict and the concrete regression do not depend on it. The manifest names the controls that take too long."""
    if not c.get("playback", True):
        return None
    limit = LIMITS["kani_playback"]
    command = kani_command(work / "target-kani", work / "playback.json", [c["harness"]], limit=limit, playback=True)
    try:
        _, out, _ = run(command, cwd=crate, timeout=2 * limit)
    except Failure:
        out = ""
    found = re.search(r"Concrete playback unit test.*?```\n(.*?)```", out, re.S)
    if found and "kani::concrete_playback_run" in found.group(1):
        return found.group(1)
    return None


def evidence_text(c, head, shown, generated, old):
    """What a counterexample file says. On a slow computer there may be no generated inputs this time. Those of an earlier run stay if
    they belong to the same mutation and the same violated assertions."""
    text = f"{head}\n\n" + "\n".join(shown) + "\n\n"
    if generated is not None:
        return text + generated
    if c.get("playback", True) and old.startswith(text) and "kani::concrete_playback_run" in old:
        return old
    return text + f"No generated inputs. Concrete case: regressions::{c['regression']}\n"


def control(c, work):
    """Applies one mutation to a copy and requires a refutation by the verifier and a failing regression."""
    kernel = work / "crates/tdc-ir/src/kernel"
    shutil.rmtree(kernel, ignore_errors=True)
    shutil.copytree(KERNEL, kernel, copy_function=shutil.copyfile)
    target = kernel / c["file"]
    text = target.read_text()
    need(text.count(c["old"]) == 1, f"{c['id']}: the mutated text occurs {text.count(c['old'])} times")
    target.write_text(text.replace(c["old"], c["new"]))
    crate = work / "verification/kani"
    evidence = RESULTS / "counterexamples" / f"{c['id']}.txt"
    head = f"negative control {c['id']}: {c['file']}: {c['old'].strip()!r} -> {c['new'].strip()!r}"
    begin = time.monotonic()
    if "harness" in c:
        export = work / "control.json"
        export.unlink(missing_ok=True)
        command = kani_command(work / "target-kani", export, [c["harness"]], limit=LIMITS["kani_control"])
        code, out, err = run(command, cwd=crate, timeout=2 * LIMITS["kani_control"])
        need(export.is_file(), f"{c['id']}: kani gave no verdict: {err[-800:]}")
        data = json.loads(export.read_text())
        [r] = data["verification_results"]["results"]
        failed = [x for x in r["checks"] if x["status"] == "Failure"]
        # Only a violated assertion counts; running out of bounds, time or memory does not.
        refuted = code != 0 and r["status"] != "Success" and any(x["category"] == "assertion" for x in failed)
        need(not any(x["category"] == "unwind" for x in failed), f"{c['id']}: unwinding bound exceeded")
        shown = [x["description"] for x in failed]
        text = "\n".join(shown)
    else:
        code, result, functions, err = verus_run(kernel / "mod.rs")
        refuted = (code != 0 and result["errors"] > 0 and not result["encountered-vir-error"]
                   and functions.get(c["function"], {}).get("success") is False)
        shown = re.findall(r"^error: (?!aborting)(.*)$", err, re.M)
        text = err.replace(str(work) + "/", "")
    need(refuted, f"{c['id']}: the broken rule was NOT refuted ({text[:300]})")
    evidence.parent.mkdir(parents=True, exist_ok=True)
    if "harness" in c:
        evidence.write_text(evidence_text(c, head, shown, playback(c, work, crate), evidence.read_text() if evidence.is_file() else ""))
    else:
        evidence.write_text(f"{head}\n\n{text}")
    code, out, _ = cargo_test(crate, work / "target-test", "--exact", f"regressions::{c['regression']}")
    need(code != 0 and "1 failed" in out, f"{c['id']}: regression {c['regression']} does not detect the mutation")
    row = {"id": c["id"], "proof": c["proof"], "file": f"crates/tdc-ir/src/kernel/{c['file']}", "target": c.get("harness", c.get("function")),
           "outcome": "refuted", "violated": shown[:4], "counterexample": str(evidence.relative_to(ROOT)),
           "regression": c["regression"]}
    elapsed = time.monotonic() - begin
    note_times({c["id"]: elapsed})
    print(f"control {c['id']}: refuted in {elapsed:.1f} s", flush=True)
    return row


def controls(only=()):
    versions = {"kani": kani_version(), "verus": verus_version()}
    chosen = [c for c in MANIFEST["controls"] if not only or c["id"] in only]
    need(chosen, "no such control")
    if not only:
        need({p["id"] for p in MANIFEST["proofs"] if p["id"][0] in "KV"} <= {c["proof"] for c in chosen}, "a proof has no negative control")
    begin = time.monotonic()
    code, out, err = cargo_test(CRATE, ROOT / "verification/kani/target/regressions")
    need(code == 0, "regressions fail on the production kernel: " + (out + err)[-800:])
    passed = int(re.search(r"(\d+) passed", out).group(1))
    before = {f: f.read_bytes() for f in KERNEL.rglob("*.rs")}
    work = pathlib.Path(tempfile.mkdtemp(prefix="tdl-controls-"))
    rows, failures = [], []
    try:
        shutil.copytree(CRATE, work / "verification/kani", ignore=shutil.ignore_patterns("target"))
        for c in chosen:
            try:
                rows.append(control(c, work))
            except Failure as e:
                failures.append(str(e))
                print("FAIL", e, flush=True)
    finally:
        shutil.rmtree(work)
    if any(f.read_bytes() != b for f, b in before.items()):
        failures.append("the production kernel changed while controls ran")
    if not only:
        note_times({"controls": time.monotonic() - begin})
        write("controls.json", {"kind": "negative controls on mutated copies", "command": "scripts/verify-controls.sh",
                                "versions": versions, "inputs": inputs(),
                                "regressions_on_production": passed, "expected": len(MANIFEST["controls"]),
                                "outcome": "fail" if failures else "pass", "failures": failures, "controls": rows})
    need(not failures, "; ".join(failures))
    print(f"controls: {len(rows)} of {len(chosen)} mutations refuted; {passed} regressions pass on production")


def summarize():
    """Joins the three parts, if all of them belong to the present sources, and returns the rows."""
    parts, now = {}, inputs()
    for name in ("kani", "verus", "controls"):
        f = RESULTS / f"{name}.json"
        need(f.is_file(), f"{f} is missing")
        parts[name] = json.loads(f.read_text())
        need(parts[name].get("inputs") == now, f"{name}.json belongs to another version of the kernel, the harnesses or the manifest")
    refuted = {}
    for c in parts["controls"]["controls"]:
        refuted.setdefault(c["proof"], []).append(c["id"])
    rows = []
    for tool in ("kani", "verus"):
        d = parts[tool]
        for p in d["proofs"]:
            rows.append({k: p.get(k) for k in ("id", "production_symbols", "statement", "bounds", "scope", "outcome", "counterexample")}
                        | {"tool": tool, "version": d["version"], "command": d["command"], "kind": d["kind"],
                           "negative_controls": refuted.get(p["id"], [])})
    good = all(p["outcome"] == "pass" for p in parts.values()) and {r["id"] for r in rows} == {p["id"] for p in MANIFEST["proofs"]}
    write("summary.json", {"outcome": "pass" if good else "fail", "proofs": rows})
    need(good, "summary: not every part passed")
    return rows


def summary():
    rows, times = summarize(), note_times({})
    print("proof  tool   outcome   seconds  controls")
    for r in rows:
        print(f"{r['id']:<6} {r['tool']:<6} {r['outcome']:<9} {times.get(r['id'], 0):>7.1f}  {len(r['negative_controls'])}")


def main():
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("verification cancelled"))
    action, *rest = sys.argv[1:] or [""]
    actions = {"audit": lambda: print(json.dumps(audit())), "kani": kani, "verus": verus,
               "controls": lambda: controls(rest), "summary": summary}
    if action not in actions:
        sys.exit(__doc__)
    # A failed run must not leave an older green result behind.
    part = action in ("kani", "verus", "controls") and not rest
    if part:
        for f in {f"{action}.json", "summary.json"}:
            (RESULTS / f).unlink(missing_ok=True)
    try:
        actions[action]()
    except Failure as e:
        sys.exit(f"verification failed: {e}")
    if part:
        try:
            summarize()
        except Failure as e:
            print(f"no summary.json yet: {e}")


main()
