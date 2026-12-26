"""The production bridge inside the stand-in for TouchDesigner, driven by the real `tdl` program over HTTP."""
import contextlib
import functools
import io
import json
import os
import pathlib
import re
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


RESERVED = []


def free_port():
    """A port for this process alone. Linux gives a bound port to nobody else, but lets the bridge listen there once both sockets allow it."""
    s = socket.socket()
    s.bind((ADDRESS, 0))
    port = s.getsockname()[1]
    if sys.platform == "linux":
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        RESERVED.append(s)
    else:
        s.close()
    return port


@functools.lru_cache(None)
def small_schemas():
    """The schemas with a default catalog of only the classes that a test, a program or a reviewed file names. `tdl` reads the catalog with every
    command, and a small one costs a third of the time. The temporary directory lives as long as the process."""
    full = pathlib.Path(ROOT, "schemas")
    made = tempfile.TemporaryDirectory(prefix="tdl schemas ")
    small = pathlib.Path(made.name, "schemas")
    shutil.copytree(full, small)
    texts = [p.read_text("utf-8") for d in ("tests/bridge", "examples", "stdlib", "scripts") for p in pathlib.Path(ROOT, d).rglob("*") if p.suffix in (".py", ".tdl")]
    texts += [(full / f).read_text("utf-8") for f in ("contracts.json", "adapters/stage-a.json")]
    named = set(re.findall(r"\w+", "\n".join(texts)))
    file = small / "td-2025.33550-windows.json"
    catalog = json.loads(file.read_text("utf-8"))
    catalog["classes"] = {k: v for k, v in catalog["classes"].items() if k in named}
    file.write_text(json.dumps(catalog), "utf-8")
    return made


def quiet(f, *a, **k):
    with contextlib.redirect_stdout(io.StringIO()):
        return f(*a, **k)


def approving(tokens):
    """Arguments of `tdl` that say yes to each of these approvals."""
    return [x for t in tokens for x in ("--approve", t)]


class Rig(unittest.TestCase):
    example = "touchdesigner"
    # Whether `tdl` gets the catalog as it is, for tests about the catalog itself.
    full_catalog = False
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
        self.env = {"HOME": self.tmp, "PATH": "/nowhere", "TDL_SCHEMAS": os.path.join(ROOT if self.full_catalog else small_schemas().name, "schemas")}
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

    def read_file(self, name):
        with open(os.path.join(self.dir, name), encoding="utf-8") as f:
            return f.read()

    def write_file(self, name, text):
        with open(os.path.join(self.dir, name), "w", encoding="utf-8") as f:
            f.write(text)

    def edit_file(self, name, old, new):
        text = self.read_file(name)
        self.assertIn(old, text)
        self.write_file(name, text.replace(old, new))

    def source(self, body):
        self.write_file("src/main.tdl", "(module stage)\n(defpatch main []\n%s)\n" % body)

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

    def approve_all(self):
        """Sends with every approval that the plan asks for. Returns the plan that asked."""
        p = self.plan()
        self.sync(*approving(p["approvals_missing"]))
        return p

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

    def lose_reply(self, after=None):
        """The write happens, the answer never arrives."""
        service = self.runtime.listener._server.service
        real, calls = service.calls["tdl_apply"], []

        def lost(a):
            v = real(a)
            calls.append(v)
            if after:
                after()
            raise ConnectionError("the network went away")

        service.calls["tdl_apply"] = lost
        self.addCleanup(service.calls.__setitem__, "tdl_apply", real)
        return calls, lambda: service.calls.__setitem__("tdl_apply", real)

    @contextlib.contextmanager
    def bridge_without(self, capability):
        """The bridge says hello as an earlier version did, which had no such capability."""
        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_hello"]

        def earlier(a):
            v = real(a)
            v["capabilities"].pop(capability)
            return v

        calls["tdl_hello"] = earlier
        try:
            yield
        finally:
            calls["tdl_hello"] = real


__all__ = ["ADDRESS", "PROJECT", "ROOT", "TDL", "Rig", "SANDBOX", "approving", "fake_td", "free_port", "install", "manage", "quiet", "td"]
