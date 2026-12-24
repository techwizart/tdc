"""The production bridge inside the stand-in for TouchDesigner, driven by the real `tdl` program over HTTP."""
import contextlib
import io
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, ROOT)
sys.dont_write_bytecode = True

import fake_td  # noqa: E402
from bridge import install, manage  # noqa: E402

td = fake_td.td
TDL = os.environ.get("TDL_BIN") or os.path.join(ROOT, os.environ.get("CARGO_TARGET_DIR", "target"), "debug", "tdl")
ADDRESS = os.environ.get("TDL_TEST_ADDRESS", "127.0.0.1")
PROJECT = "cd86f61b-83ca-442d-ac85-3c21fdd3410a"
SANDBOX = "/project1/tdl_sandbox"


def free_port():
    with socket.socket() as s:
        s.bind((ADDRESS, 0))
        return s.getsockname()[1]


def quiet(f, *a, **k):
    with contextlib.redirect_stdout(io.StringIO()):
        return f(*a, **k)


class Rig(unittest.TestCase):
    example = "touchdesigner"
    environment = {}
    token_env = ""

    def setUp(self):
        td.hooks.clear()
        td.follow_renames, td.paused = True, False
        fake_td.VIOLATIONS.clear()
        fake_td.SINGLE.clear()
        td.new_project()
        self.tmp = tempfile.mkdtemp(prefix="tdl bridge ü ")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.addCleanup(self.shut)
        self.dir = os.path.join(self.tmp, "project")
        shutil.copytree(os.path.join(ROOT, "examples", self.example), self.dir)
        self.port = free_port()
        self.url = "http://%s:%d/mcp" % (ADDRESS, self.port)
        self.edit_file("tdl.toml", "http://192.168.1.100:9876/mcp", self.url)
        self.env = {"HOME": self.tmp, "PATH": "/nowhere", "TDL_SCHEMAS": os.path.join(ROOT, "schemas")}
        self.env.update(self.environment)
        self.state = os.path.join(self.tmp, "state")
        self.prepare()

    def prepare(self):
        self.install()

    def install(self, **k):
        given = {"address": ADDRESS, "port": self.port, "state": self.state, "token_env": self.token_env}
        return quiet(install.install, **dict(given, **k))

    def sandbox(self):
        """The component as a person would make it before the first plan."""
        return self.op() or td.op("/project1").create("baseCOMP", "tdl_sandbox")

    def inside(self):
        o = self.op()
        return [] if o is None else o.children

    def shut(self):
        r = getattr(sys, "_tdl_bridge_runtime", None)
        if r is not None:
            r.close()
        self.assertEqual(fake_td.VIOLATIONS, [], "a worker touched a TouchDesigner object")

    # ---- the program

    def start(self, *args, env=None):
        e = dict(self.env, **(env or {}))
        return subprocess.Popen([TDL, "--project", self.dir, *args], env=e, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def finish(self, p, frames=True):
        out = []
        reader = threading.Thread(target=lambda: out.append(p.communicate()))
        reader.start()
        end = time.monotonic() + 60
        while reader.is_alive():
            if frames:
                td.frame()
            time.sleep(0.001)
            if time.monotonic() > end:
                p.kill()
                raise AssertionError("tdl hangs")
        self.stderr = out[0][1]
        try:
            return p.returncode, json.loads(out[0][0])
        except ValueError:
            raise AssertionError("no JSON: %r %r" % out[0]) from None

    def tdl(self, *args, env=None, frames=True):
        return self.finish(self.start(*args, env=env), frames)

    def ok(self, *args, **k):
        code, v = self.tdl(*args, **k)
        self.assertEqual(code, 0, json.dumps(v, indent=1)[:3000])
        return v

    def fails(self, code, want, *args, **k):
        got, v = self.tdl(*args, **k)
        text = json.dumps(v)
        self.assertEqual((got, want in text), (code, True), "exit %s, expected %s with %s: %s" % (got, code, want, text[:1500]))
        return v

    # ---- everyday steps

    def edit_file(self, name, old, new):
        path = os.path.join(self.dir, name)
        with open(path, encoding="utf-8") as f:
            text = f.read()
        self.assertIn(old, text)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text.replace(old, new))

    def source(self, body):
        with open(os.path.join(self.dir, "src", "main.tdl"), "w", encoding="utf-8") as f:
            f.write("(module stage)\n(defpatch main []\n%s)\n" % body)

    @property
    def change(self):
        return os.path.join(self.tmp, "change.json")

    def plan(self, *more):
        return self.ok("plan", "--out", self.change, *more)

    def apply_args(self, *more):
        with open(self.change, encoding="utf-8") as f:
            c = json.load(f)
        return ["apply", self.change, "--expect-revision", c["plan"]["base_revision"], "--expect-plan", c["plan_hash"], *more]

    def sync(self, *more):
        p = self.plan(*more)
        self.ok(*self.apply_args())
        return p["operations"]

    def settled(self):
        self.assertEqual(self.plan()["operations"], [])

    # ---- the other side

    @property
    def runtime(self):
        return sys._tdl_bridge_runtime

    def op(self, name=None):
        return td.op(SANDBOX if name is None else SANDBOX + "/" + name)

    def writes(self):
        """Every request that changed the project, from the journal of the bridge."""
        rows = self.runtime.journal._db.execute("SELECT count(*) FROM steps WHERE state='done'").fetchone()
        return rows[0]


__all__ = ["ADDRESS", "PROJECT", "ROOT", "TDL", "Rig", "SANDBOX", "fake_td", "free_port", "install", "manage", "quiet", "td"]
