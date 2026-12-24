#!/usr/bin/env python3
"""Drives the real `tdl` against a TouchDesigner bridge and writes a JSON report. Run it on the Linux machine.

    scripts/windows-conformance.py --smoke                 no manual action: create, change, replay, replan
    scripts/windows-conformance.py                         steps 1 to 7, pauses for the person at TouchDesigner
    scripts/windows-conformance.py --visual --project examples/audio-visual
    scripts/windows-conformance.py --token-test            optional, needs a configured token on both sides
    scripts/windows-conformance.py --components URL        components, instances, panel, .tox, manual edits, import, recovery.
                                                           Makes its own project; steps in docs/BRIDGE.md

It needs a fresh, empty sandbox root. The project directory is copied, your files are not changed.
Answer a pause with Enter when done, or with `skip`. A skipped or unanswered pause never counts as passed.
"""
import argparse
import datetime
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent


class Failed(Exception):
    pass


class Skipped(Exception):
    pass


class Relay:
    """Forwards to the bridge from this computer and can lose the reply to a write after it happened."""

    def __init__(self, authority):
        self.authority, self.drop, self.dropped = authority, False, 0
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.url = "http://127.0.0.1:%d/mcp" % self.listener.getsockname()[1]
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self):
        while True:
            try:
                c, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self._one, args=(c,), daemon=True).start()

    def _one(self, c):
        with c:
            try:
                c.settimeout(30)
                data = b""
                while b"\r\n\r\n" not in data:
                    data += c.recv(65536) or self._end()
                head, body = data.split(b"\r\n\r\n", 1)
                size = int(re.search(rb"(?i)\r\ncontent-length: *(\d+)", head)[1])
                while len(body) < size:
                    body += c.recv(65536) or self._end()
                head = re.sub(rb"(?i)\r\nhost: [^\r]*", b"\r\nHost: " + self.authority.encode(), head)
                host, port = self.authority.rsplit(":", 1)
                with socket.create_connection((host, int(port)), 10) as up:
                    up.settimeout(60)
                    up.sendall(head + b"\r\n\r\n" + body)
                    reply = b""
                    while x := up.recv(65536):
                        reply += x
                if self.drop and b'"tdl_apply"' in body:
                    self.dropped += 1
                    return
                c.sendall(reply)
            except OSError:
                pass

    @staticmethod
    def _end():
        raise OSError("closed")

    def close(self):
        self.listener.close()


class Run:
    folder = "project"

    def __init__(self, a):
        self.a, self.steps, self.commands, self.current = a, [], [], None
        self.dir = Path(a.work) / self.folder
        if self.dir.exists():
            sys.exit("%s exists already; choose a new --work directory" % self.dir)
        self.prepare()
        self.toml = self.dir / "tdl.toml"
        m = re.search(r'(?m)^url = "http://([^/"]+)/mcp"', self.toml.read_text("utf-8"))
        if not m:
            sys.exit("%s has no host url" % (Path(a.project) / "tdl.toml"))
        self.authority = m[1]
        self.main = self.dir / "src/main.tdl"
        self.facts = {}

    def prepare(self):
        shutil.copytree(self.a.project, self.dir, ignore=shutil.ignore_patterns(".tdl"))

    # ---- program

    def tdl(self, *args, env=None):
        t = time.monotonic()
        p = subprocess.run(
            [self.a.tdl, "--project", str(self.dir), *args], capture_output=True, text=True, timeout=180, env=dict(os.environ, **(env or {}))
        )
        try:
            v = json.loads(p.stdout)
        except ValueError:
            raise Failed("tdl %s printed no JSON: %s" % (args[0], p.stderr[:500])) from None
        self.commands.append({"step": self.current, "args": list(args), "exit": p.returncode, "seconds": round(time.monotonic() - t, 3)})
        return p.returncode, v

    def ok(self, *args, **k):
        code, v = self.tdl(*args, **k)
        if code:
            raise Failed("tdl %s ended with %d: %s" % (" ".join(args), code, json.dumps(v, ensure_ascii=False)[:1500]))
        return v

    def fails(self, code, text, *args, **k):
        got, v = self.tdl(*args, **k)
        s = json.dumps(v, ensure_ascii=False)
        self.want(got == code and text in s, "tdl %s: expected exit %d with `%s`, got %d: %s" % (" ".join(args), code, text, got, s[:1000]))
        return v

    @staticmethod
    def want(condition, message):
        if not condition:
            raise Failed(message)

    @property
    def change(self):
        return str(self.dir / "change.json")

    def plan(self, *more):
        return self.ok("plan", "--out", self.change, *more)["operations"]

    def arguments(self, *more):
        c = json.loads(Path(self.change).read_text("utf-8"))
        return ["apply", self.change, "--expect-revision", c["plan"]["base_revision"], "--expect-plan", c["plan_hash"], *more]

    def sync(self, *more):
        ops = self.plan(*more)
        self.ok(*self.arguments())
        return ops

    def settled(self):
        ops = self.plan()
        self.want(ops == [], "the plan after read-back is not empty: %s" % json.dumps(ops)[:800])

    def source(self, body):
        self.main.write_text("(module stage)\n(defpatch main []\n%s)\n" % body, "utf-8")

    def stage(self, gain):
        self.source(
            """  (let [src (td/constantCHOP :id "source1" :const0value 0.25)
        scaled (td/mathCHOP :id "scale1" :inputs [src] :gain %s)
        result (td/nullCHOP :id "result1" :inputs [scaled])]
    (outputs :value result))"""
            % gain
        )

    def snapshot(self):
        path = str(self.dir / "live.json")
        v = self.ok("snapshot", "--out", path)
        s = json.loads(Path(path).read_text("utf-8"))
        return v["revision"], {o["name"]: o for o in s["objects"]}, s

    def output(self, name="result1"):
        o = self.ok("observe", name, "--samples", "1", "--cook")["operators"][0]
        self.want(not o["errors"], "%s reports: %s" % (name, o["errors"]))
        return o["channels"][0]["values"][0]

    def near(self, want, name="result1", within=1e-6):
        got = self.output(name)
        self.want(got is not None and abs(got - want) <= within, "%s gives %r, expected %r" % (name, got, want))
        self.note("%s = %r" % (name, got))

    def gain(self):
        return self.snapshot()[1]["scale1"]["params"]["gain"]["value"]

    # ---- person

    def note(self, text):
        self.steps[-1]["notes"].append(text)
        print("    " + text, file=sys.stderr, flush=True)

    def act(self, tag, text):
        """A manual action. Enter: done."""
        if self.a.smoke:
            raise Skipped("needs a person")
        print("\n>>> ACTION [%s]\n%s\n>>> Enter when done, or `skip`: " % (tag, text), file=sys.stderr, flush=True)
        line = sys.stdin.readline()
        if not line or line.strip().lower() == "skip":
            raise Skipped("the action `%s` was skipped" % tag)
        self.steps[-1]["manual"].append({"action": tag, "answer": "done"})

    def see(self, tag, text):
        """Something only a person can observe. Only `y` passes."""
        if self.a.smoke:
            raise Skipped("needs a person")
        print("\n>>> LOOK [%s]\n%s\n>>> y / n / skip: " % (tag, text), file=sys.stderr, flush=True)
        line = sys.stdin.readline().strip().lower()
        self.steps[-1]["manual"].append({"observation": tag, "answer": line or "none"})
        if line in ("", "skip"):
            raise Skipped("the observation `%s` was not made" % tag)
        self.want(line == "y", "a person answered no to: %s" % text)

    # ---- order

    def step(self, number, name, f):
        self.current = name
        self.steps.append({"step": number, "name": name, "result": "running", "notes": [], "manual": []})
        print("\n[%s] %s" % (number, name), file=sys.stderr, flush=True)
        s = self.steps[-1]
        try:
            f()
            s["result"] = "passed"
        except Skipped as e:
            s["result"], s["reason"] = "skipped", str(e)
        except (Failed, OSError, subprocess.SubprocessError, KeyError, IndexError, TypeError, ValueError) as e:
            s["result"], s["reason"] = "failed", "%s: %s" % (type(e).__name__, e)
        print("    -> %s %s" % (s["result"], s.get("reason", "")), file=sys.stderr, flush=True)
        return s["result"] == "passed"

    def connect(self):
        first, second = self.ok("doctor"), self.ok("doctor")
        self.want(first["session"] == second["session"], "two commands saw different sessions")
        self.want(first["ready_to_write"], "writes are not enabled: set mutations = true")
        self.facts = {k: first.get(k) for k in ("host", "authentication", "live_conformance", "bridge", "session")}
        self.facts["target"] = next(c["detail"] for c in first["checks"] if c["check"] == "target")
        self.want(first["operators"] == {"managed": 0, "other": 0}, "the sandbox is not empty: %s" % json.dumps(first["operators"]))
        if self.a.token_test == self.a.visual:
            self.want(first["authentication"] == "none", "the default run is made without a token")

    def create(self):
        self.stage("2.0")
        kinds = [o["kind"] for o in self.plan()]
        self.want(kinds == ["CreateNode"] * 3, "expected three new operators, got %s" % kinds)
        self.ok(*self.arguments())
        self.near(0.5)
        self.settled()

    def modify(self):
        before = {k: o["handle"] for k, o in self.snapshot()[1].items()}
        self.stage("3.0")
        ops = self.plan()
        self.want([(o["kind"], o.get("field")) for o in ops] == [("SetParam", "gain")], "expected one change of gain: %s" % json.dumps(ops))
        args = self.arguments("--request-id", "conformance-replay")
        self.ok(*args)
        self.near(0.75)
        revision, now, _ = self.snapshot()
        self.want({k: o["handle"] for k, o in now.items()} == before, "an operator was replaced")
        again = self.ok(*args)
        self.want(again["receipt"].get("replayed") is True, "the replay was not recognized")
        self.want(self.snapshot()[0] == revision, "the replay changed the network")
        self.settled()

    def conflicts(self):
        self.act("gain-2.5", "In TouchDesigner set scale1, Multiply (gain) to 2.5, and move the node scale1 to another place.")
        self.want(self.gain() == 2.5, "gain is not 2.5 in the snapshot")
        place = self.snapshot()[1]["scale1"]["position"]
        self.stage("4.0")
        self.fails(3, "main/scale1#par.gain", "plan", "--out", self.change)
        self.want(self.gain() == 2.5, "a conflict wrote something")
        self.ok("sync", "resolve", "main/scale1#par.gain", "live")
        self.sync()
        self.want(self.gain() == 2.5, "the choice `live` did not keep the manual value")
        self.note("conflict reported without writes; `live` kept 2.5 as an override")
        self.ok("sync", "release", "main/scale1", "gain")
        self.sync()
        self.want(self.gain() == 4.0, "after the release the program did not win")
        self.act("gain-5", "Set the gain of scale1 to 5.")
        self.stage("6.0")
        self.fails(3, "main/scale1#par.gain", "plan", "--out", self.change)
        self.ok("sync", "resolve", "main/scale1#par.gain", "source")
        self.sync()
        self.want(self.gain() == 6.0, "the choice `source` was not applied")
        self.act("gain-4.5", "Set the gain of scale1 to 4.5. Do not change the program.")
        self.ok("sync", "pull")
        self.settled()
        self.want(self.gain() == 4.5, "the manual edit was lost")
        self.ok("sync", "write-back", "main/scale1", "gain")
        self.want(":gain 4.5" in self.main.read_text("utf-8"), "the source does not hold 4.5")
        self.settled()
        self.want(self.snapshot()[1]["scale1"]["position"] == place, "the manual position changed")

    def structure(self):
        self.act("own-noise", "In the sandbox create a Noise CHOP by hand and name it mine.")
        mine = self.snapshot()[1]["mine"]
        body = """  (let [src (td/constantCHOP :id "source1" :const0value 0.25)
        other (td/constantCHOP :id "source2" :const0value 1.0)
        scaled (td/mathCHOP :id "scale1" :inputs [%s] :gain 4.5)
        %s (td/lagCHOP :id "smooth" :inputs [scaled] :lag1 0.1 :lag2 0.1)
        grain (td/noiseTOP :id "grain") shown (td/levelTOP :id "shown" :inputs [grain] :brightness1 0.5)
        result (td/nullCHOP :id "result1" :inputs [scaled])]
    (outputs :value result :image shown%s))"""
        before = {k: o["handle"] for k, o in self.snapshot()[1].items()}
        self.source(body % ("src", "smooth", " :smooth smooth"))
        self.sync()
        self.settled()
        self.source(body % ("other", "smooth", " :smooth smooth"))
        ops = self.sync()
        self.want([o["kind"] for o in ops] == ["SetInput"], "expected one rewired slot: %s" % json.dumps(ops))
        self.near(4.5)
        now = self.snapshot()[1]
        self.want({k: now[k]["handle"] for k in before} == before, "an existing operator was replaced")
        self.want(now["mine"] == mine, "the hand-made operator changed")
        for n in ("smooth", "shown"):
            o = self.ok("observe", n)["operators"][0]
            self.want(not o["errors"], "%s reports %s" % (n, o["errors"]))
        # A rename by hand is an edit of its own; giving the name back to the program renames the same object.
        self.act("rename", "Rename smooth to soft.")
        handle = self.snapshot()[1]["soft"]["handle"]
        self.ok("sync", "pull")
        self.settled()
        self.ok("sync", "release", "main/smooth", "name")
        ops = self.sync()
        self.want([o["kind"] for o in ops] == ["RenameNode"], "expected one rename: %s" % json.dumps(ops))
        self.want(self.snapshot()[1]["smooth"]["handle"] == handle, "the rename replaced the operator")
        text = self.main.read_text("utf-8")
        text = re.sub(r'(?m)^ *smooth \(td/lagCHOP.*\n', "", text).replace(" :smooth smooth", "")
        self.main.write_text(text, "utf-8")
        self.plan()
        self.fails(3, "delete:main/smooth", *self.arguments())
        self.want("smooth" in self.snapshot()[1], "a deletion without approval happened")
        self.sync("--approve", "delete:main/smooth")
        now = self.snapshot()[1]
        self.want("smooth" not in now and now["mine"] == mine, "the deletion is wrong")
        self.settled()

    def interruptions(self):
        relay, direct = Relay(self.authority), self.toml.read_text("utf-8")
        gain = lambda a, b: self.main.write_text(self.main.read_text("utf-8").replace(":gain " + a, ":gain " + b), "utf-8")  # noqa: E731
        now = re.search(r":gain ([0-9.]+)", self.main.read_text("utf-8"))[1]
        try:
            self.toml.write_text(direct.replace("http://%s/mcp" % self.authority, relay.url), "utf-8")
            gain(now, "7.0")
            self.plan()
            relay.drop = True
            self.fails(5, "E720", *self.arguments())
            self.want(relay.dropped == 1, "the write was sent %d times" % relay.dropped)
            reasons = self.ok("plan", "--out", self.change)["readiness"]["reasons"]
            self.want(any("tdl recover" in r for r in reasons), "the plan hides the unresolved request: %s" % reasons)
            self.fails(5, "E720", *self.arguments())
            self.want(relay.dropped == 1, "a second write was sent before the first was resolved")
            relay.drop = False
            self.want(self.ok("recover")["requests"][0]["phase"] == "confirmed", "the lost reply was not resolved")
            self.want(self.gain() == 7.0, "the write is missing")
            self.settled()
            self.note("reply lost after the write: one write, resolved by status and read-back")
            self.fails(4, "E401", "--catalog", self.a.other_catalog, "plan")
            if self.a.smoke:
                return
            gain("7.0", "8.0")
            self.plan()
            relay.drop = True
            self.fails(5, "E720", *self.arguments())
            relay.drop = False
        finally:
            relay.close()
            self.toml.write_text(direct, "utf-8")
        self.act("replace-source1", "Delete source1. Create a new Constant CHOP in the sandbox, name it source1 and set its first value to 0.25.")
        self.fails(5, "main/source1", "recover")
        self.note("recovery refused the replaced operator and kept the old base")
        self.act("adopt-source1", "In the Textport run:  install.adopt(['source1'])\n(after  import sys; sys.path.insert(0, r'C:\\tdl'); from bridge import install )")
        session = self.tdl("doctor")[1]["session"]
        self.ok("sync", "adopt", "--confirm-session", session, "--replaced", "main/source1")
        self.sync()
        self.settled()
        self.act("reopen", "Save this disposable project under a new name, close TouchDesigner and open the saved project.")
        self.fails(3, "earlier host session", "doctor")
        self.fails(3, "E712", "plan")
        session = self.tdl("doctor")[1]["session"]
        self.ok("sync", "adopt", "--confirm-session", session)
        self.settled()
        self.note("a partly executed batch is covered offline only; there is no safe way to provoke one here")

    def independence(self):
        self.act("lan-off", "Disconnect this Linux computer from the network (for example `nmcli networking off`).")
        self.see("still-cooking", "Does TouchDesigner keep running without the laptop (the timeline moves, no error dialog)?")
        self.act("lan-on", "Connect the network again (`nmcli networking on`) and wait until it is up.")
        self.ok("doctor")
        self.settled()
        self.see("neighbors", "Is everything outside the sandbox and the component /tdl_bridge as it was before this run?")
        names = sorted(self.snapshot()[1])
        self.act("uninstall", "In the Textport run:  install.uninstall()")
        self.fails(2, "cannot connect", "doctor")
        self.see("graph-stays", "Are these operators still in the sandbox: %s ?" % ", ".join(names))

    def visual(self):
        self.plan()
        self.ok(*self.arguments())
        self.settled()
        for n in ("beat", "smooth", "image", "glow", "result"):
            o = self.ok("observe", n)["operators"][0]
            self.want(not o["errors"], "%s reports %s" % (n, o["errors"]))
        self.see("pulse", "Open the viewer of `result` in the sandbox. Does the brightness of the image pulse about once per second?")

    def token(self):
        name = re.search(r'(?m)^token_env = "(\w+)"', self.toml.read_text("utf-8"))
        self.want(name is not None, "set token_env in tdl.toml first (docs/BRIDGE.md, appendix A)")
        name = name[1]
        self.want(self.ok("doctor")["authentication"] == "shared token", "the token mode is off")
        self.stage("2.0")
        self.sync()
        revision = self.snapshot()[0]
        text = self.toml.read_text("utf-8")
        self.fails(2, "401", "doctor", env={name: "x" * 40})
        self.toml.write_text(re.sub(r"(?m)^token_env = .*\n", "", text), "utf-8")
        self.fails(2, "401", "doctor")
        self.toml.write_text(text, "utf-8")
        self.want(self.snapshot()[0] == revision, "a refused client changed something")
        old = os.environ[name]
        self.act("rotate", "Windows: put a NEW secret into %s for TouchDesigner, restart TouchDesigner or run install.restart().\nWrite the same secret into the file %s on this computer." % (name, self.dir / "new-token"))
        new = (self.dir / "new-token").read_text("utf-8").strip()
        (self.dir / "new-token").unlink()
        self.fails(2, "401", "doctor", env={name: old})
        os.environ[name] = new
        self.want(self.tdl("doctor")[1]["authentication"] == "shared token", "the new token does not work")
        self.toml.write_text(re.sub(r"(?m)^token_env = .*\n", "", text), "utf-8")
        self.act("anonymous", "Windows: clear the parameter Token Environment Variable of /tdl_bridge.")
        self.want(self.tdl("doctor")[1]["authentication"] == "none", "the bridge still wants a token")

    def report(self):
        bad = [s for s in self.steps if s["result"] == "failed"]
        skipped = [s for s in self.steps if s["result"] == "skipped"]
        live = self.facts.get("live_conformance")
        v = {
            "format": "tdl.conformance/1",
            "started": self.started,
            "finished": now(),
            "mode": "components" if self.a.components else "smoke" if self.a.smoke else "token" if self.a.token_test else "visual" if self.a.visual else "full",
            # A stand-in host says so itself. Its results are never live evidence.
            "evidence": {"unknown": "live host", "modeled": "stand-in host, not live evidence"}.get(live, "no host was reached"),
            "result": "failed" if bad else "incomplete" if skipped else "passed",
            "host": self.facts,
            "steps": self.steps,
            "commands": self.commands,
        }
        out = Path(self.a.report)
        out.write_text(json.dumps(v, indent=2, ensure_ascii=False) + "\n", "utf-8")
        print("\n%s (%s). Report: %s" % (v["result"].upper(), v["evidence"], out), file=sys.stderr)
        return 1 if bad else 3 if skipped and not self.a.smoke else 0

    def all(self):
        self.started = now()
        if self.step(1, "connection and empty sandbox", self.connect):
            if self.a.visual:
                self.step("visual", "a channel drives an image", self.visual)
            elif self.a.token_test:
                self.step("token", "valid, wrong, missing and rotated tokens", self.token)
            elif self.step(2, "create, cooked output 0.5, empty replan", self.create) and self.step(
                3, "one edit, same objects, replay without writes", self.modify
            ):
                if self.a.smoke:
                    self.step(6, "lost reply, recovery, wrong catalog", self.interruptions)
                else:
                    good = self.step(4, "conflict, both decisions, override, write-back", self.conflicts)
                    good = good and self.step(5, "branch, rewire, rename, delete, image and stateful operators", self.structure)
                    good = good and self.step(6, "lost reply, replaced operator, reopened project", self.interruptions)
                    if good:
                        self.step(7, "independence from the laptop and removal", self.independence)
        return self.report()


class Parts(Run):
    """What components can do, in a project of its own. Every action in TouchDesigner is a few lines for the Textport."""

    folder = "tdl_conformance"
    root = "/project1/tdl_conformance"

    # White boxes without light under a camera without perspective: the brightness of the picture is the part that they cover.
    SCENE = """  (let [world (component :class baseCOMP
                (let [skin (td/constantMAT :id "skin" :colorr 1.0 :colorg 1.0 :colorb 1.0)
                      places (td/patternCHOP :id "places" :channelname "tx" :length LENGTH :wavetype "rampcyclic" :numcycles 1.0
                               :fromrange1 0.0 :fromrange2 1.0 :torange1 -1.75 :torange2 1.75)
                      boxes (component :class geometryCOMP :initial :empty :material (ref skin)
                              :instancing INSTANCES :instancecountmode "oplength" :instanceop (ref places) :instancetx "tx"
                              (td/boxSOP :id "box" :sizex 0.25 :sizey 0.25 :sizez 0.25 :flags {:render true :display true}))
                      cam (td/cameraCOMP :id "cam" :tz 5.0 :projection "ortho" :orthowidth 4.0)]
                  (td/renderTOP :id "view" :camera (ref cam) :geometry (ref boxes) :resolutionw 256 :resolutionh 256)))
        mean (td/analyzeTOP :id "mean" :inputs [world] :op "average")
        light (td/toptoCHOP :id "light" :downloadtype "immediate" :top (ref mean))]
    (outputs :image world :light light))"""

    HAND = """  (let [src (td/constantCHOP :id "src" :const0value VALUE)
        box (component [CONTROLS]
              (td/mathCHOP :id "scale" :inputs [src] :gain GAIN))
        result (td/nullCHOP :id "result1" :inputs [box])]
    (outputs :value result))"""
    GAIN = "gain (slider 0.5 0.0 2.0)"

    def prepare(self):
        subprocess.run([self.a.tdl, "new", str(self.dir), self.a.components], check=True, stdout=subprocess.DEVNULL)
        if self.a.catalog:
            f = self.dir / "tdl.toml"
            text = re.sub(r"(?m)^(catalog|adapters) = .*\n", "", f.read_text("utf-8"))
            f.write_text(re.sub(r"(?m)^(root = .*)$", r'\1\ncatalog = "%s"' % self.a.catalog, text), "utf-8")

    def agree(self):
        """Sends with every approval that is asked for: nothing in this project is worth keeping."""
        needs = self.plan_whole()["approvals_missing"]
        if needs:
            self.note("approved: " + ", ".join(needs))
        return self.sync(*[x for t in needs for x in ("--approve", t)])

    def plan_whole(self, *more):
        return self.ok("plan", "--out", self.change, *more)

    def handles(self):
        return {n: o["handle"] for n, o in self.snapshot()[1].items()}

    def same(self, before):
        now = self.handles()
        self.want(all(now.get(n) == h for n, h in before.items()), "an operator was replaced or lost: %s" % [n for n, h in before.items() if now.get(n) != h])

    def textport(self, tag, text, more=""):
        self.act(tag, "In the Textport of TouchDesigner paste:\n\n%s\n%s" % (text.replace("ROOT", self.root), more))

    def scene(self, length=4, instances="true"):
        self.source(self.SCENE.replace("LENGTH", str(length)).replace("INSTANCES", instances))

    def near(self, want, name="result1", within=1e-6):
        """A change can need another frame until it is in the picture."""
        for _ in range(12):
            got = self.output(name)
            if got is not None and abs(got - want) <= within:
                break
            time.sleep(0.25)
        super().near(want, name, within)

    # Each box covers 1/256 of the picture.
    def boxes(self, n):
        self.near(n / 256, "light", 0.0008)

    def nested(self):
        self.scene(instances="false")
        self.agree()
        names = self.snapshot()[1]
        self.want({"world", "world/boxes", "world/boxes/box"} <= set(names), "the nested components are not there: %s" % sorted(names))
        self.settled()
        self.boxes(1)

    def instancing(self):
        before = self.handles()
        self.scene()
        ops = self.agree()
        self.want([(o["kind"], o.get("field")) for o in ops] == [("SetParam", "instancing")], "expected one change: %s" % json.dumps(ops)[:800])
        self.boxes(4)
        self.scene(8)
        ops = self.agree()
        self.want([(o["kind"], o.get("field")) for o in ops] == [("SetParam", "length")], "expected one change: %s" % json.dumps(ops)[:800])
        self.boxes(8)
        self.same(before)
        self.settled()

    def imported(self):
        before = self.handles()
        self.snapshot()
        v = self.ok("import", str(self.dir / "live.json"), "--out", str(self.dir / "imported"))
        self.main.write_text(Path(v["source"]).read_text("utf-8"), "utf-8")
        for level in ("O0", "O1"):
            ops = self.ok("--opt-level", level, "plan", "--out", self.change)["operations"]
            self.want(ops == [], "the imported program differs at %s: %s" % (level, json.dumps(ops)[:800]))
        text = self.main.read_text("utf-8")
        self.want(":length 8" in text, "the imported program does not hold the number of boxes")
        self.main.write_text(text.replace(":length 8", ":length 6"), "utf-8")
        self.want(len(self.agree()) == 1, "one edit of the imported program made more than one change")
        self.boxes(6)
        self.same(before)
        self.settled()

    def panel(self):
        shutil.copytree(HERE / "examples/paint/shaders", self.dir / "shaders")
        text = (HERE / "examples/paint/src/main.tdl").read_text("utf-8")
        # The drawing alone is measured, without the scene behind it.
        for a, b in (
            ("{:picture picture ", "{:picture picture :drawing drawing "),
            ("        out (td/nullTOP", """        mean (td/analyzeTOP :id "mean" :inputs [(get easel :drawing)] :op "average")
        light (td/toptoCHOP :id "light" :downloadtype "immediate" :top (ref mean))
        out (td/nullTOP"""),
            ("(outputs :image out)", "(outputs :image out :light light)"),
        ):
            self.want(a in text, "examples/paint has changed: %s" % a)
            text = text.replace(a, b)
        self.main.write_text(text, "utf-8")
        self.agree()
        self.settled()
        self.near(0.0, "light")
        self.textport(
            "stroke",
            """g = op('ROOT/easel'); g.par.Edit = True
g.openViewer()
run("args[0].interactMouse(0.2, 0.3, left=True)", g, delayFrames=30)
run("args[0].interactMouse(0.8, 0.6, left=True)", g, delayFrames=40)
run("args[0].interactMouse(0.8, 0.6)", g, delayFrames=50)""",
            "\nand wait a second. The viewer has to be open: TouchDesigner calculates only what is shown.",
        )
        drawn = self.output("light")
        self.want(0.02 < drawn < 0.12, "one stroke should cover about 5 percent of the picture, but `light` is %r" % drawn)
        self.note("one stroke: %.4f" % drawn)
        before = self.handles()
        self.main.write_text(text.replace(":diffr 0.25", ":diffr 0.6"), "utf-8")
        self.want(len(self.agree()) == 1, "one edit made more than one change")
        self.near(drawn, "light", 0.002)
        self.same(before)
        self.settled()
        self.see(
            "hand",
            "Open the viewer of %s/easel (right click, View...).\nEdit is on: does the left button draw exactly under the mouse, without gaps?\n"
            "Edit off: does a pressed mouse turn the shape behind the drawing, and does the drawing stay?" % self.root,
        )

    def files(self):
        part = (HERE / "examples/tox/part/src/main.tdl").read_text("utf-8")
        self.main.write_text(part, "utf-8")
        self.agree()
        self.textport("save-first", "op('ROOT/pulse').save(r'C:\\tdl\\first.tox')", "\n(any directory that exists)")
        second = part.replace("(slider 0.5 0.0 1.0", "(slider 0.25 0.0 1.0").replace("[speed (slider", '[note (text "")\n                          speed (slider')
        self.want(second.count("note (text") == 1 and "slider 0.25" in second, "examples/tox/part has changed")
        self.main.write_text(second, "utf-8")
        self.agree()
        parts = self.dir / "parts"
        parts.mkdir()
        self.textport("save-second", "op('ROOT/pulse').save(r'C:\\tdl\\second.tox')", "\nThen copy first.tox and second.tox to this computer, into\n%s" % parts)
        for n in ("first", "second"):
            self.want((parts / (n + ".tox")).is_file(), "%s/%s.tox is missing" % (parts, n))
        self.learn("first")
        shutil.copy(HERE / "examples/tox/src/main.tdl", self.main)
        self.agree()
        self.settled()
        self.moves("both")
        self.textport("depth", "op('ROOT/slow').par.Depth = 0.9")
        self.learn("second")
        self.agree()
        self.settled()
        now = self.snapshot()[1]
        value = lambda n, p: now[n]["params"][p]["value"]  # noqa: E731
        self.want(value("slow", "Depth") == 0.9, "the value set by hand was lost: %r" % value("slow", "Depth"))
        self.want((value("slow", "Speed"), value("fast", "Speed"), value("fast", "Depth")) == (0.5, 4.0, 0.2), "a value of the program was lost")
        self.want(sorted(now) == ["both", "fast", "level", "slow"], "something is left over: %s" % sorted(now))
        self.moves("both")

    def learn(self, name):
        shutil.copy(self.dir / "parts" / (name + ".tox"), self.dir / "parts/pulse.tox")
        sha = hashlib.sha256((self.dir / "parts/pulse.tox").read_bytes()).hexdigest()
        v = self.ok("schema", "learn", "parts/pulse.tox", "--approve", "load:parts/pulse.tox#" + sha)
        self.note("%s.tox: inputs %s, outputs %s, parameters %s" % (name, v["inputs"], v["outputs"], v["parameters"]))

    def moves(self, name):
        seen = [self.output(name) for _ in range(5)]
        self.want(len(set(seen)) > 1, "%s stands still at %r" % (name, seen[0]))

    def hand(self, value="1.0", controls=GAIN, gain="gain"):
        self.source(self.HAND.replace("VALUE", value).replace("CONTROLS", controls).replace("GAIN", gain))

    def manual(self):
        self.hand()
        self.agree()
        self.near(0.5)
        self.textport(
            "own-work",
            "b = op('ROOT/box'); b.par.Gain = 1.5; b.appendCustomPage('Mine').appendFloat('Own'); b.par.Own = 0.7; b.create(noiseCHOP, 'mine')",
        )
        self.near(1.5)
        self.want("box/mine" in self.snapshot()[1], "the operator that was made by hand is not in the snapshot")
        before = self.handles()
        self.hand("2.0", self.GAIN.replace("0.5", "0.25") + " extra (toggle false)")
        self.agree()
        self.near(3.0)
        self.same(before)
        self.settled()
        # A control that somebody moved goes only with a yes, and a component with an operator of a person never.
        self.hand("2.0", "extra (toggle false)", "1.0")
        needs = self.plan_whole()["approvals_missing"]
        self.want(any(t.startswith("delete:") and t.endswith("#Gain") for t in needs), "the loss of Gain is not asked for: %s" % needs)
        self.fails(3, "#Gain", *self.arguments())
        self.source('  (let [result (td/constantCHOP :id "result1b")] (outputs :value result))')
        code, v = self.tdl("plan", "--out", self.change)
        if code == 0:
            code, v = self.tdl("plan", "--out", self.change, *[x for t in v["approvals_missing"] for x in ("--approve", t)])
        if code == 0:
            code, v = self.tdl(*self.arguments())
        self.want(code == 3 and "main/box/@" in json.dumps(v), "a component with somebody's work in it could be deleted: exit %d %s" % (code, json.dumps(v)[:800]))
        self.same(before)
        self.hand("2.0", self.GAIN.replace("0.5", "0.25") + " extra (toggle false)")
        self.settled()
        self.near(3.0)
        self.see("own-page", "Does %s/box still have the page Mine with Own = 0.7, and the Noise CHOP `mine` inside?" % self.root)

    def recovery(self):
        relay, direct = Relay(self.authority), self.toml.read_text("utf-8")
        before = self.handles()
        controls = self.GAIN.replace("0.5", "0.25") + " extra (toggle false)"
        try:
            self.toml.write_text(direct.replace("http://%s/mcp" % self.authority, relay.url), "utf-8")
            self.hand("3.0", controls)
            self.plan()
            relay.drop = True
            self.fails(5, "E720", *self.arguments())
            relay.drop = False
            self.want(self.ok("recover")["requests"][0]["phase"] == "confirmed", "the lost reply was not resolved")
        finally:
            relay.close()
            self.toml.write_text(direct, "utf-8")
        self.want(relay.dropped == 1, "the write was sent %d times" % relay.dropped)
        self.settled()
        self.near(4.5)
        self.same(before)
        self.act("reopen", "Save this disposable project under a new name, close TouchDesigner and open the saved project.")
        self.fails(3, "earlier host session", "doctor")
        self.fails(3, "E712", "plan")
        self.ok("sync", "adopt", "--confirm-session", self.tdl("doctor")[1]["session"])
        self.settled()
        self.near(4.5)
        self.hand("4.0", controls)
        self.want(len(self.agree()) == 1, "one edit after opening the project again made more than one change")
        self.near(6.0)

    def remove(self):
        self.textport("remove", "op('ROOT').destroy()")
        self.want(self.tdl("doctor")[1]["operators"] == {"managed": 0, "other": 0}, "the component is still there")

    def all(self):
        self.started = now()
        if self.step(1, "connection, own component is empty", self.connect):
            # Each step brings its own program, so a failure does not hide the next one.
            good = self.step(2, "nested Geometry COMP: created and rendered", self.nested)
            good = good and self.step(3, "hardware instances: one change each, same objects", self.instancing)
            if good:
                self.step(4, "import: the same network, an empty plan, one edit", self.imported)
            self.step(5, "panel: a stroke by mouse, kept through a change", self.panel)
            self.step(6, ".tox: learned, used twice, a new version", self.files)
            if self.step(7, "values, pages and operators made by hand stay", self.manual):
                self.step(8, "lost reply, reopened project", self.recovery)
            self.step(9, "cleaning up", self.remove)
        return self.report()


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--project", default=str(HERE / "examples/touchdesigner"), help="directory with tdl.toml of the sandbox")
    p.add_argument("--tdl", default=os.environ.get("TDL_BIN") or shutil.which("tdl") or str(HERE / "target/release/tdl"))
    p.add_argument("--work", help="new directory for the copied project and its state")
    p.add_argument("--report", default="conformance-report.json")
    p.add_argument("--other-catalog", default="2025.33550-macos-arm64", help="a catalog that does not belong to the host")
    p.add_argument("--components", metavar="URL", help="address of the bridge")
    p.add_argument("--catalog", help="with --components: catalog of the build, if it is not the usual one")
    p.add_argument("--smoke", action="store_true")
    p.add_argument("--visual", action="store_true")
    p.add_argument("--token-test", action="store_true")
    a = p.parse_args()
    if not os.access(a.tdl, os.X_OK):
        sys.exit("there is no tdl program at %s; run `cargo build --release` or pass --tdl" % a.tdl)
    os.environ.setdefault("TDL_SCHEMAS", str(HERE / "schemas"))
    a.tdl, a.report = str(Path(a.tdl).resolve()), str(Path(a.report).resolve())
    a.work = a.work or str(HERE / ".tdl" / ("conformance-" + time.strftime("%Y%m%d-%H%M%S")))
    os.makedirs(a.work, exist_ok=True)
    sys.exit((Parts if a.components else Run)(a).all())


if __name__ == "__main__":
    main()
