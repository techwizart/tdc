"""Runs the live conformance script against the stand-in host, with a robot in place of the person at TouchDesigner."""
import json
import os
import subprocess
import sys
import threading
import time
import unittest

from rig import ROOT, TDL, Rig, fake_td, install, quiet, td  # isort: skip
from test_tox import pulse  # isort: skip

SCRIPT = os.path.join(ROOT, "scripts", "windows-conformance.py")


class Conformance(Rig):
    def drive(self, *args, skip=()):
        report = os.path.join(self.tmp, "report.json")
        env = dict(self.env, TDL_BIN=TDL)
        p = subprocess.Popen(
            [sys.executable, "-B", SCRIPT, "--project", self.dir, "--work", os.path.join(self.tmp, "work"), "--report", report, *args],
            env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, encoding="utf-8",
        )  # fmt: skip
        lines, todo = [], []

        def read():
            for x in p.stderr:
                lines.append(x)
                if x.startswith((">>> ACTION [", ">>> LOOK [")):
                    todo.append((x.split("[")[1].split("]")[0], x.startswith(">>> LOOK")))

        t = threading.Thread(target=read)
        t.start()
        end = time.monotonic() + 120
        while p.poll() is None:
            td.frame()
            if todo:
                tag, look = todo.pop(0)
                if tag in skip:
                    p.stdin.write("skip\n")
                else:
                    act = getattr(self, ("see_" if look else "do_") + tag.replace("-", "_").replace(".", "_"), None if look else ())
                    if act != None:  # noqa: E711
                        act()
                    p.stdin.write("y\n" if look else "\n")
                p.stdin.flush()
            time.sleep(0.001)
            if time.monotonic() > end:
                p.kill()
                self.fail("the script hangs:\n" + "".join(lines)[-3000:])
        t.join()
        p.stdin.close(), p.stderr.close()
        with open(report, encoding="utf-8") as f:
            v = json.load(f)
        self.log = "".join(lines)
        return p.returncode, v

    def do_gain_2_5(self):
        self.op("scale1").par.gain.val = 2.5
        self.op("scale1").nodeX = 640

    def do_gain_5(self):
        self.op("scale1").par.gain.val = 5

    def do_gain_4_5(self):
        self.op("scale1").par.gain.val = 4.5

    def do_own_noise(self):
        self.op().create("noiseCHOP", "mine")

    def do_rename(self):
        self.op("smooth").name = "soft"

    def do_replace_source1(self):
        self.op("source1").destroy()
        self.op().create("constantCHOP", "source1").par.const0value.val = 0.25

    def do_adopt_source1(self):
        quiet(install.adopt, ["source1"])

    def do_reopen(self):
        td.reopen()

    def do_lan_off(self):
        pass

    def do_lan_on(self):
        pass

    def do_uninstall(self):
        quiet(install.uninstall)

    def results(self, v):
        return {str(s["step"]): s["result"] for s in v["steps"]}

    def test_the_whole_script(self):
        code, v = self.drive()
        self.assertEqual((code, self.results(v)), (0, {str(i): "passed" for i in range(1, 8)}), self.log[-3000:])
        self.assertEqual(v["result"], "passed")
        self.assertIn("not live evidence", v["evidence"])

    def test_smoke_needs_nobody(self):
        code, v = self.drive("--smoke")
        self.assertEqual((code, self.results(v)), (0, {"1": "passed", "2": "passed", "3": "passed", "6": "passed"}), self.log[-3000:])
        # The second run finds an occupied sandbox and touches nothing.
        n = self.writes()
        os.rename(os.path.join(self.tmp, "work"), os.path.join(self.tmp, "work1"))
        code, v = self.drive("--smoke")
        self.assertEqual((code, self.results(v), self.writes()), (1, {"1": "failed"}, n))

    def test_a_skipped_action_is_never_a_pass(self):
        code, v = self.drive(skip=("gain-2.5",))
        self.assertEqual((code, v["result"], self.results(v)["4"]), (3, "incomplete", "skipped"))


class ConformanceComponents(Conformance):
    """The person, and the few results that the stand-in cannot calculate: what a render, a drawing and a wave look like.
    It also does not calculate the expression that reads a control."""

    test_smoke_needs_nobody = test_a_skipped_action_is_never_a_pass = None
    OPEN = "/project1/tdl_conformance"

    def setUp(self):
        super().setUp()
        self.drawn, self.time, real = 0.0, 0, fake_td.OP._value

        def value(o):
            if o.OPType == "toptoCHOP":
                box = self.op("world/boxes")
                return self.drawn if box is None else (int(self.op("world/places").par.length.val) if box.par.instancing.val else 1) / 256
            if o.name == "both":
                self.time += 1
                return float(self.time)
            if o.name == "scale":
                return self.op("src").par.const0value.val * self.op("box").par.Gain.val
            return real(o)

        fake_td.OP._value = value
        self.addCleanup(setattr, fake_td.OP, "_value", real)

    def op(self, name=None):
        return td.op(self.OPEN if name is None else self.OPEN + "/" + name)

    def do_stroke(self):
        self.op("easel").par.Edit.val, self.drawn = True, 0.05

    def do_save_first(self):
        self.assertIn("Depth", [p.name for p in self.op("pulse").customPars])

    def do_save_second(self):
        self.assertIn("Note", [p.name for p in self.op("pulse").customPars])
        for name, gain in (("first", 2.0), ("second", 3.0)):
            with open(os.path.join(self.tmp, "work", "tdl_conformance", "parts", name + ".tox"), "wb") as f:
                f.write(pulse(gain=gain))

    def do_depth(self):
        self.op("slow").par.Depth.val = 0.9

    def do_own_work(self):
        b = self.op("box")
        b.par.Gain.val = 1.5
        b.appendCustomPage("Mine").appendFloat("Own")
        b.par.Own.val = 0.7
        b.create("noiseCHOP", "mine")

    def see_own_page(self):
        self.assertEqual((self.op("box").par.Own.val, self.op("box/mine").OPType), (0.7, "noiseCHOP"))

    def do_remove(self):
        self.op().destroy()

    def test_the_whole_script(self):
        code, v = self.drive("--components", self.url, "--catalog", "2025.33550-windows")
        self.assertEqual((code, self.results(v)), (0, {str(i): "passed" for i in range(1, 10)}), self.log[-5000:])
        self.assertIn("not live evidence", v["evidence"])
        self.assertIsNone(self.op())

    def test_a_skipped_file_step_still_cleans_up(self):
        code, v = self.drive("--components", self.url, "--catalog", "2025.33550-windows", skip=("save-first",))
        self.assertEqual((code, v["result"], self.results(v)["6"], self.results(v)["9"]), (3, "incomplete", "skipped", "passed"), self.log[-3000:])
        self.assertIsNone(self.op())


class ConformanceVisual(Conformance):
    example = "audio-visual"
    test_smoke_needs_nobody = test_a_skipped_action_is_never_a_pass = None

    def test_the_whole_script(self):
        code, v = self.drive("--visual")
        self.assertEqual((code, self.results(v)), (0, {"1": "passed", "visual": "passed"}), self.log[-3000:])


class ConformanceToken(Conformance):
    environment = {"TDL_BRIDGE_TOKEN": "first-secret-0123456789"}
    token_env = "TDL_BRIDGE_TOKEN"
    test_smoke_needs_nobody = test_a_skipped_action_is_never_a_pass = None

    def prepare(self):
        self.edit_file("tdl.toml", "timeout_ms = 10000", 'timeout_ms = 10000\ntoken_env = "TDL_BRIDGE_TOKEN"')
        folder = os.path.join(self.tmp, ".config", "tdl")
        os.makedirs(folder)
        with open(os.path.join(folder, "hosts.toml"), "w", encoding="utf-8") as f:
            f.write('[[host]]\nurl = "%s"\ntoken_env = "TDL_BRIDGE_TOKEN"\n' % self.url)
        os.environ["TDL_BRIDGE_TOKEN"] = self.environment["TDL_BRIDGE_TOKEN"]
        self.addCleanup(os.environ.pop, "TDL_BRIDGE_TOKEN", None)
        super().prepare()

    def do_rotate(self):
        os.environ["TDL_BRIDGE_TOKEN"] = "second-secret-0123456789"
        with open(os.path.join(self.tmp, "work", "project", "new-token"), "w", encoding="utf-8") as f:
            f.write("second-secret-0123456789\n")
        quiet(install.restart)

    def do_anonymous(self):
        td.op("/tdl_bridge").par.Tokenenv.val = ""
        quiet(install.restart)

    def test_the_whole_script(self):
        code, v = self.drive("--token-test")
        self.assertEqual((code, self.results(v)), (0, {"1": "passed", "token": "passed"}), self.log[-3000:])
        self.assertNotIn("secret-0123456789", json.dumps(v))


if __name__ == "__main__":
    unittest.main()
