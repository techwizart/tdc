"""The checks that no file is forgotten, each with a mistake that it must find, and the bridge as the installer stores it in a project."""
import os
import pathlib
import re
import shutil
import sys
import tempfile
import unittest

from rig import ROOT, Rig, install, td  # isort: skip
from bridge import introspect  # isort: skip

sys.path.insert(0, os.path.join(ROOT, "tools", "bridge"))
import check_api  # noqa: E402
import check_package  # noqa: E402

BRIDGE = pathlib.Path(ROOT, "bridge")
# A piece of the interface that TouchDesigner declares, in the form of `check_api.declared`.
CALLS = {"destroy": [(0, 0, set())], "create": [(1, 3, {"OPtype", "name", "initialize"})], "sort": [(0, 99, set())], "find": [(0, 2, {"pattern"})], "connect": [(1, 1, {"target"})]}
NAMES = set(CALLS) | {"op", "app", "isMainThread", "run", "families", "passive", "project"}


class Copy(unittest.TestCase):
    """A copy of the bridge to make mistakes in."""

    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.dir = pathlib.Path(d.name, "bridge")
        shutil.copytree(BRIDGE, self.dir, ignore=shutil.ignore_patterns("__pycache__"))

    def edit(self, name, old, new):
        text = (self.dir / name).read_text("utf-8")
        self.assertIn(old, text)
        (self.dir / name).write_text(text.replace(old, new, 1), "utf-8")

    def add(self, name, text):
        with open(self.dir / name, "a", encoding="utf-8") as f:
            f.write(text)


class Modules(Copy):
    def problems(self):
        return check_package.module_problems(self.dir)

    def finds(self, *texts):
        found = self.problems()
        for t in texts:
            self.assertTrue(any(re.search(t, x) for x in found), (t, found))

    def test_the_bridge_as_it_is(self):
        self.assertEqual(self.problems(), [])
        self.assertEqual(check_package.listed(check_package.ast.parse((BRIDGE / "install.py").read_text("utf-8"))), install.MODULES)

    def test_a_module_is_missing_or_named_too_often(self):
        self.add("extra.py", "")
        self.finds("extra.py is missing in MODULES")
        self.edit("install.py", '"manage",\n', '"manage", "extra", "canon", "install", "nothing",\n')
        self.finds("canon more than once", "MODULES names nothing, and there is no such file", "MODULES names install, which is never loaded")
        self.assertFalse(any("extra" in x for x in self.problems()))

    def test_a_module_that_others_need_is_missing(self):
        self.edit("install.py", '"execute", ', "")
        self.finds("execute.py is missing in MODULES", r"apply.py:\d+ execute is loaded later")

    def test_the_wrong_order(self):
        self.edit("install.py", '"canon", "settings",', '"settings",')
        self.edit("install.py", '"manage",\n', '"manage", "canon",\n')
        self.finds(r"journal.py:\d+ canon is loaded later", r"form.py:\d+ canon is loaded later")

    def test_imports_are_seen_wherever_they_stand(self):
        for text in ("def f():\n    from . import server\n", "def f():\n    from .server import Listener\n", "try:\n    from . import VERSION, server\nexcept ImportError:\n    pass\n"):
            with self.subTest(text=text):
                self.setUp()
                self.add("canon.py", text)
                self.finds("server is loaded later")

    def test_imports_of_what_does_not_exist(self):
        self.add("install.py", "from . import nothing\nfrom .manage import start, nobody\n")
        self.add("canon.py", "def f():\n    from .. import tools\n    from bridge import settings\n    import bridge.settings\n")
        self.finds("there is no module nothing", "manage has no nobody", "leaves the package", "bridge: inside TouchDesigner", "bridge.settings: inside TouchDesigner")


class Calls(unittest.TestCase):
    def test_modules_behind_the_host_call_each_other_directly(self):
        """The calling rule of introspect.py."""
        for m in ("panel", "reading", "shapes", "toxfile", "upgrade", "uses", "writing"):
            used = set(re.findall(r"\bhost\.(\w+)\(", (BRIDGE / (m + ".py")).read_text("utf-8")))
            self.assertEqual([f for f in used if getattr(introspect.Host, f).__module__ != "bridge.introspect"], [], m)


class Interface(Copy):
    def check(self):
        return check_api.check(self.dir, NAMES, CALLS)

    def test_the_bridge_as_it_is(self):
        bad, n = self.check()
        self.assertEqual(bad, [])
        self.assertGreater(n, 20)

    def test_a_wrong_call_is_found_in_every_file(self):
        """Also in a new one, and in those that have nothing to do with operators today."""
        (self.dir / "extra.py").write_text("", "utf-8")
        files = sorted(self.dir.glob("*.py"))
        for f in files:
            with open(f, "a", encoding="utf-8") as out:
                out.write("\n\ndef wrong(o, td):\n    o.destroy(1)\n    td.nothing\n")
        found = "\n".join(self.check()[0])
        for f in files:
            self.assertRegex(found, r"(?m)^%s:\d+ o\.destroy\(1\) does not fit" % re.escape(f.name))
            self.assertRegex(found, r"(?m)^%s:\d+ td\.nothing is not declared" % re.escape(f.name))

    def test_only_what_the_bridge_defines_is_left_out(self):
        self.add("execute.py", "\n\ndef wrong(host, form, self):\n    form.destroy(1)\n    self.host.destroy(2)\n    self.destroy(3)\n    host.create(*'abcdefg')\n")
        bad = self.check()[0]
        self.assertEqual([x.split(" ")[1] for x in bad], ["form.destroy(1)", "self.host.destroy(2)", "self.destroy(3)"])

    def test_an_exception_has_to_be_one(self):
        self.edit("execute.py", "self.results, self.made, self.unlocked = [], [], []", "self.results, self.made, self.unlocked = self.host.root(self.scope), [], []")
        self.assertIn("execute.py self.results.sort is no exception: it is not made as a list", self.check()[0])
        self.edit("execute.py", "self.results.sort(", "sorted(")
        self.assertIn("execute.py self.results.sort is no exception: there is no such call", self.check()[0])


class Selection(unittest.TestCase):
    def test_no_test_module_is_forgotten(self):
        here = pathlib.Path(__file__).parent
        every = {f.stem for f in here.glob("test_*.py")}
        self.assertEqual(set(check_package.test_modules(here)), every)
        self.assertEqual(set(check_package.test_modules(here, both=True)), every - set(check_package.LOOPBACK))
        with tempfile.TemporaryDirectory() as d:
            for t in [*every, "test_new"]:
                pathlib.Path(d, t + ".py").touch()
            # A new one runs everywhere until somebody says why not.
            self.assertIn("test_new", check_package.test_modules(d))
            self.assertIn("test_new", check_package.test_modules(d, both=True))
            pathlib.Path(d, "test_tox.py").unlink()
            self.assertRaisesRegex(ValueError, "test_tox", check_package.test_modules, d)

    def test_the_script_runs_what_is_selected(self):
        text = pathlib.Path(ROOT, "scripts", "bridge-test.sh").read_text("utf-8")
        self.assertEqual(re.findall(r"run (?:loopback|private) (\$\S+)", text), ["$all", '$both"'])
        self.assertNotIn("test_", re.sub(r"test_\*", "", text))


class Disk:
    """Stands before all other ways to import, and notes who still asks for a file of the bridge."""

    def __init__(self):
        self.asked = []

    def find_spec(self, name, path=None, target=None):
        if name.split(".")[0] in ("bridge", "tdl_bridge_live"):
            self.asked.append(name)
            raise ImportError("%s is not in the project" % name)


class Stored(Rig):
    def test_the_component_holds_the_files_and_runs_from_them_alone(self):
        comp = td.op("/tdl_bridge")
        files = {"src_" + ("init" if f.stem == "__init__" else f.stem): f.read_text("utf-8") for f in BRIDGE.glob("*.py") if f.stem != "install"}
        self.assertEqual({o.name: o.text for o in comp.children if o.name.startswith("src_")}, files)
        self.runtime.close()
        disk, before = Disk(), {k: sys.modules.pop(k) for k in list(sys.modules) if k.split(".")[0] in ("bridge", "tdl_bridge_live")}
        sys.meta_path.insert(0, disk)
        try:
            comp.op("boot").module.start()
            live = {k: m for k, m in sys.modules.items() if k.startswith("tdl_bridge_live")}
        finally:
            sys.meta_path.remove(disk)
            sys.modules.update({k: m for k, m in before.items() if k.startswith("bridge")})
        self.assertEqual((disk.asked, "bridge" in live), ([], False))
        self.assertEqual(set(live), {"tdl_bridge_live"} | {"tdl_bridge_live." + m for m in install.MODULES})
        self.assertFalse([k for k, m in live.items() if getattr(m, "__file__", None)])
        self.ok("doctor")


if __name__ == "__main__":
    unittest.main()
