"""Runs the live conformance script against the stand-in host, with a robot in place of the person at TouchDesigner."""
import json
import os
import subprocess
import sys
import threading
import time
import unittest

from rig import ROOT, TDL, Rig, install, quiet, td  # isort: skip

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
                    if not look:
                        getattr(self, "do_" + tag.replace("-", "_").replace(".", "_"))()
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
