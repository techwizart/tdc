#!/usr/bin/env python3
"""Measures on a real host whether one combined operator gives the same samples as the chain it replaces.

    scripts/optimizer-conformance.py --url http://ADDRESS:9876/mcp [--catalog FILE --adapters FILE] [--keep]

Works in a component of its own, /project1/tdl_optimizer_test, with a project id of its own, and removes its operators
at the end. Three parts:

1. Pairs that the optimizer combines must give the same samples as the chain. This is the evidence for `fold_rounds`.
2. Pairs that it refuses are measured too, to see whether the refusal is needed.
3. The whole workflow: a network at O0, the migration to O1, a change behind the back of the project, the decision about
   it, and the way back to O0. Every step compares the samples of all outputs.

Exit 0: everything that the optimizer relies on holds. Exit 1: it does not. Exit 2: no measurement.
"""
import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
ROOT = "/project1/tdl_optimizer_test"
PROJECT = "0c0f5f0e-6a53-4d0c-9a3b-7d1f6f1f0b6e"


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def nearest(q):
    """Fraction to single precision with one rounding (ties to even), for values in the normal range."""
    guess = f32(float(q))
    bits = struct.unpack("<i", struct.pack("<f", guess))[0]
    near = [struct.unpack("<f", struct.pack("<i", bits + d))[0] for d in (-1, 0, 1)]
    return min(near, key=lambda c: (abs(Fraction(c) - q), struct.unpack("<i", struct.pack("<f", c))[0] & 1))


# name, chain of (inputs, parameters), combined operator. `x` and `y` are noise, `prev` the step before. A name with a
# question mark is a pair that the optimizer refuses.
CASES = []
for g, o in ((2.2, 1.1), (0.3, -0.7), (1.0000001, 3.3333333)):
    CASES += [
        ("gain, post ?", [("x", {"gain": g}), ("prev", {"postoff": o})], ("x", {"gain": g, "postoff": o})),
        ("add, gain ?", [("x", {"postoff": o}), ("prev", {"gain": g})], ("x", {"preoff": o, "gain": g})),
        ("add, gain, post ?", [("x", {"postoff": o}), ("prev", {"gain": g}), ("prev", {"postoff": g})], ("x", {"preoff": o, "gain": g, "postoff": g})),
        ("abs, gain, post ?", [("x", {"preop": "pos"}), ("prev", {"gain": g}), ("prev", {"postoff": o})], ("x", {"preop": "pos", "gain": g, "postoff": o})),
        ("negate, gain", [("x", {"preop": "negate"}), ("prev", {"gain": g})], ("x", {"preop": "negate", "gain": g})),
        ("x + y, gain, post ?", [("x y", {"chopop": "add"}), ("prev", {"gain": g}), ("prev", {"postoff": o})], ("x y", {"chopop": "add", "gain": g, "postoff": o})),
        ("x * y, post", [("x y", {"chopop": "mul"}), ("prev", {"postoff": o})], ("x y", {"chopop": "mul", "postoff": o})),
        ("x - y, gain", [("x y", {"chopop": "sub"}), ("prev", {"gain": g})], ("x y", {"chopop": "sub", "gain": g})),
        ("abs, post", [("x", {"preop": "pos"}), ("prev", {"postoff": o})], ("x", {"preop": "pos", "postoff": o})),
        ("max, gain", [("x y", {"chopop": "max"}), ("prev", {"gain": g})], ("x y", {"chopop": "max", "gain": g})),
        ("k - x", [("k x", {"chopop": "sub", "_k": o})], ("x", {"preop": "negate", "postoff": o})),
    ]
SHAPES = {"one": 1, "many": 64}


def program():
    rows, names = [], []

    def op(name, inputs, par):
        text = " ".join(":%s %s" % (k, json.dumps(v)) for k, v in par.items() if k[0] != "_")
        rows.append('%s (td/mathCHOP :id "%s" :inputs [%s] %s)' % (name, name, inputs, text))

    for s, n in SHAPES.items():
        for v, seed in (("x", 3.0), ("y", 8.0)):
            rows.append(
                '%s%s (td/noiseCHOP :id "%s%s" :type "random" :seed %s :amp 7.3 :start 0.0 :end %s :startunit "samples" :endunit "samples" '
                ':channelname "chan[1-32]" :timeslice false)' % (v, s, v, s, seed, float(n - 1))
            )
        for i, (_, chain, one) in enumerate(CASES):
            prev = ""
            wires = lambda text: " ".join(prev if w == "prev" else "k%s%d" % (s, i) if w == "k" else w + s for w in text.split())  # noqa: E731, B023
            for j, (inputs, par) in enumerate(chain):
                if "_k" in par:
                    rows.append('k%s%d (td/constantCHOP :id "k%s%d" :const0value %s)' % (s, i, s, i, par["_k"]))
                name = "c%s%dstep%d" % (s, i, j)
                op(name, wires(inputs), par)
                prev = name
            op("f%s%d" % (s, i), wires(one[0]), one[1])
            names.append((s, i, prev, "f%s%d" % (s, i)))
    outs = " ".join(":%s %s" % (n, n) for _, _, a, b in names for n in (a, b))
    return "(module probe)\n(defpatch main []\n  (let [%s]\n    (outputs %s)))\n" % ("\n        ".join(rows), outs), names


def expected(case, x, y, how):
    """Result of the combined operator under one hypothesis about its intermediate precision."""
    par = dict(case[2][1])
    a, b = Fraction(x), Fraction(y)
    keep = {"each step rounded": lambda q: Fraction(nearest(q)), "double, rounded once": lambda q: Fraction(float(q)), "exact, rounded once": lambda q: q, "combined and rounded, then double": lambda q: Fraction(float(q))}[how]
    a = {"pos": abs(a), "negate": -a}.get(par.get("preop"), a)
    a = {"add": lambda: keep(a + b), "mul": lambda: keep(a * b), "sub": lambda: keep(a - b), "max": lambda: max(a, b)}.get(par.get("chopop"), lambda: a)()
    if how.startswith("combined"):
        a = Fraction(nearest(a))
    for k in ("preoff", "gain", "postoff"):
        if k in par:
            c = Fraction(f32(par[k]))
            a = keep(a * c if k == "gain" else a + c)
    return nearest(a)


FLOW = """(module flow)
(defpatch main []
  (let [nx (td/noiseCHOP :id "nx" :type "random" :seed 3.0 :amp 7.3 :start 0.0 :end 63.0 :startunit "samples" :endunit "samples" :channelname "chan[1-32]" :timeslice false)
        ny (td/noiseCHOP :id "ny" :type "random" :seed 8.0 :amp 7.3 :start 0.0 :end 63.0 :startunit "samples" :endunit "samples" :channelname "chan[1-32]" :timeslice false)
        x (channel nx 0) y (channel ny 0)
        a (* (- x y) 2.2) b (* (- x y) 2.2)
        p (+ a y) q (* b x) r (- 1.0 (abs x)) s (+ (* x y) 0.3) t (+ (* x 2.2) 1.1)]
    (outputs :p p :q q :r r :s s :t t)))
"""


def workflow(tdl, work, sync):
    """Returns one row per step. Raises when a step does not behave."""
    main, toml = work / "src/main.tdl", work / "tdl.toml"
    base = toml.read_text()
    level = lambda n: toml.write_text(base + '[optimization]\nlevel = "%s"\n' % n)  # noqa: E731
    rows = []

    def want(ok, what):
        if not ok:
            raise RuntimeError("workflow: " + what)

    def outputs():
        # Not from `tdl build`, which does not know the network: another one of several equal operators may be the one that is there.
        tdl("plan", "--out", str(work / "seen.json"))
        g = json.loads((work / "seen.json").read_text())["author"]
        names = {n["id"]: n["name"] for n in g["nodes"]}
        out = {k: names[w[0]["src"]] for k, w in g["outputs"]}
        seen = {o["name"]: o for o in tdl("observe", *out.values(), "--samples", "64", "--cook")["operators"]}
        want(not any(o["errors"] for o in seen.values()), "an operator reports an error")
        return {k: [c["values"] for c in seen[n]["channels"]] for k, n in out.items()}

    def step(name, before=None):
        plan = tdl("plan")
        changes = plan["changes"]
        ops = sync()
        want(tdl("plan")["operations"] == [], name + ": the plan after read-back is not empty")
        now = outputs()
        rows.append({"step": name, "changes": changes, "approvals": len(plan["approvals_missing"]), "operations": len(ops), "same_samples": None if before is None else now == before})
        want(before is None or now == before, name + ": the samples changed")
        return now, plan

    level("O0")
    main.write_text(FLOW)
    first, _ = step("create at O0")
    level("O1")
    again, plan = step("migrate to O1", first)
    want(any(x.startswith("optimizer:") for x in plan["approvals_missing"]), "the migration asks for no approval")
    # Another checkout of the same project plays the person who turns a knob in the network.
    other = work.parent / (work.name + "-other")
    shutil.copytree(work, other)
    (other / "src/main.tdl").write_text(FLOW.replace("2.2) b", "3.0) b").replace("(- x y) 2.2)\n", "(- x y) 3.0)\n"))
    try:
        sync(other)
    finally:
        shutil.rmtree(other)
    r = tdl("plan", fail=3)
    conflict = r["conflicts"][0]
    want(conflict["code"] == "E521" and conflict["shares"], "the edit of a shared operator is no conflict: %s" % json.dumps(r)[:500])
    address = "%s#%s" % (conflict["id"], conflict["field"])
    rows.append({"step": "a changed shared operator is refused", "conflict": address, "shares": conflict["shares"]})
    tdl("sync", "resolve", address, "live")
    split, _ = step("give the edit to one value")
    want(split["p"] != first["p"] and split["q"] == first["q"], "the edit reached the wrong value")
    level("O0")
    step("back to O0, the edit stays", split)
    return rows


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--url", required=True)
    p.add_argument("--catalog", help="catalog file or key of the installed build")
    p.add_argument("--adapters")
    p.add_argument("--tdl", default=str(HERE / "target/release/tdl"))
    p.add_argument("--report", default="optimizer-conformance.json")
    p.add_argument("--keep", action="store_true", help="leave the operators in the project")
    a = p.parse_args()
    work = Path(tempfile.mkdtemp(prefix="tdl-optimizer-"))
    (work / "src").mkdir()
    path = lambda v: str(Path(v).resolve()) if v and os.path.exists(v) else v  # noqa: E731
    more = "".join('%s = "%s"\n' % (k, path(v)) for k, v in (("catalog", a.catalog), ("adapters", a.adapters)) if v)
    (work / "tdl.toml").write_text(
        '[project]\nid = "%s"\nmain = "src/main.tdl"\n[target.stage]\nroot = "%s"\n%smutations = true\n[target.stage.host]\nprofile = "touchdesigner"\nurl = "%s"\ntimeout_ms = 60000\n'
        % (PROJECT, ROOT, more, a.url)
    )
    env = dict(os.environ, TDL_SCHEMAS=str(HERE / "schemas"))

    def tdl(*args, fail=0, at=None):
        r = subprocess.run([a.tdl, "--project", str(at or work), *args], capture_output=True, text=True, env=env)
        try:
            v = json.loads(r.stdout)
        except ValueError:
            v = {"stderr": r.stderr[-500:]}
        if r.returncode != fail:
            raise RuntimeError("tdl %s: %s" % (args[0], json.dumps(v)[:1200]))
        return v

    def sync(at=None):
        out = str((at or work) / "change.json")
        v = tdl("plan", "--out", out, at=at)
        if v["approvals_missing"]:
            v = tdl("plan", "--out", out, *[x for k in v["approvals_missing"] for x in ("--approve", k)], at=at)
        tdl("apply", out, "--expect-revision", v["base_revision"], "--expect-plan", v["plan_hash"], at=at)
        return v["operations"]

    text, names = program()
    hows = ("each step rounded", "double, rounded once", "exact, rounded once", "combined and rounded, then double")
    rows, bad, created, flow = [], 0, False, None
    try:
        (work / "src/main.tdl").write_text(text)
        created = True
        print("created %d operators in %s" % (len(sync()), ROOT), file=sys.stderr)
        read = {}
        todo = ["xone", "yone", "xmany", "ymany"] + [n for r in names for n in r[2:]]
        for i in range(0, len(todo), 8):
            for o in tdl("observe", *todo[i : i + 8], "--samples", "64", "--cook")["operators"]:
                if o["errors"]:
                    raise RuntimeError("%s: %s" % (o["name"], o["errors"]))
                read[o["name"]] = [c["values"] for c in o["channels"]]
        for s, i, chain, one in names:
            c, f, x, y = read[chain], read[one], read["x" + s], read["y" + s]
            n = 1 if CASES[i][0] == "k - x" else len(x)
            pairs = [(u, v, x[k][j], y[k][j]) for k in range(n) for j, (u, v) in enumerate(zip(c[k], f[k]))]
            differ = sum(struct.pack("<d", u) != struct.pack("<d", v) for u, v, _, _ in pairs)
            fits = {h: sum(expected(CASES[i], p, q, h) == v for _, v, p, q in pairs) for h in hows}
            distinct = sum(len({expected(CASES[i], p, q, h) for h in hows}) > 1 for _, _, p, q in pairs)
            bad += differ if "?" not in CASES[i][0] else 0
            rows.append({"case": CASES[i][0], "parameters": CASES[i][2][1], "samples_per_channel": len(x[0]), "compared": len(pairs), "different": differ, "samples_that_tell_the_hypotheses_apart": distinct, "agrees_with": fits})
        flow = workflow(tdl, work, sync)
    except (RuntimeError, OSError, KeyError, IndexError) as e:
        print("no measurement: %s" % e if len(rows) < len(names) else str(e), file=sys.stderr)
        bad += 1
        rows = rows if len(rows) == len(names) else None
    if rows is not None:
        Path(a.report).write_text(json.dumps({"format": "tdl.optimizer-conformance/1", "url": a.url, "root": ROOT, "failures": bad, "rows": rows, "workflow": flow}, indent=1) + "\n")
    if created and not a.keep:
        try:
            (work / "src/main.tdl").write_text("(module probe)\n(defpatch main [] (outputs :nothing 0.0))\n")
            print("removed %d operators; the empty component %s stays" % (len(sync()), ROOT), file=sys.stderr)
        except (RuntimeError, OSError) as e:
            print("cleanup failed: %s; the project is in %s" % (e, work), file=sys.stderr)
            sys.exit(2)
    if rows is None:
        sys.exit(2)
    for r in rows:
        print("%-20s %2d x %-5d different %-4d telling %-5d %s" % (r["case"], r["samples_per_channel"], r["compared"], r["different"], r["samples_that_tell_the_hypotheses_apart"], r["agrees_with"]))
    for r in flow or []:
        print(json.dumps(r))
    shutil.rmtree(work, ignore_errors=True)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
