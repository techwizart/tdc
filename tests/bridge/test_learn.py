"""`tdl schema learn` for built-in operators: what is asked, what becomes a fact, and that nothing stays behind."""
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest

from rig import TDL, Rig, approving, fake_td, td

PROBE = "/tdl_bridge/probe"


class Learning(Rig):
    full_catalog = True

    def prepare(self):
        super().prepare()
        # What is accepted stands beside the catalog, so every test has a schema directory of its own.
        self.schemas = os.path.join(self.tmp, "schemas")
        shutil.copytree(self.env["TDL_SCHEMAS"], self.schemas)
        self.env["TDL_SCHEMAS"] = self.schemas
        self.beside = os.path.join(self.schemas, "td-2025.33550-windows.learned.json")
        self.kept = os.path.join(self.dir, ".tdl/learned/2025.33550-windows.json")
        self.made = []
        td.hooks["create"] = lambda home, kind, name: self.made.append((home.path, home.allowCooking, kind))

    def learn(self, *names):
        return self.ok("schema", "learn", *names)

    def row(self, v, of, change):
        return next((r for r in v["diff"] if r["of"] == of and r["change"] == change), None)

    def everything(self):
        return sorted((o.path, o.id, o.OPType) for o in td.everything() if not o.path.startswith(PROBE))

    def left_over(self):
        return [o.name for o in td.op(PROBE)._kids] if td.op(PROBE) else []

    def calls(self, tool="tdl_classes"):
        """Notes the arguments of every call of a tool from now on, without those that name no operator."""
        service, seen = self.runtime.listener._server.service.calls, []
        real = service[tool]
        service[tool] = lambda a: ("names" in a and seen.append(a)) or real(a)
        self.addCleanup(service.__setitem__, tool, real)
        return seen

    def inspect(self, *what):
        return self.ok("schema", "inspect", *what)["declared"]

    # ---- the way of an answer

    def test_answers_are_shown_first_and_used_after_they_were_accepted(self):
        before = self.ok("schema", "audit")
        self.ok("lock")
        v = self.learn("mathCHOP", "mathmixPOP")
        self.assertEqual((v["asked"], v["learned"], v["conflicts"], "written" in v), (2, 2, [], False))
        self.assertEqual(self.row(v, "mathCHOP.gain", "default"), {"of": "mathCHOP.gain", "change": "default", "before": "unknown", "after": 1.0})
        self.assertEqual(self.row(v, "mathCHOP.gain", "range")["after"], [0.0, None])
        self.assertTrue(self.row(v, "mathCHOP.chopop", "menu")["after"]["closed"])
        # Until then nothing changed for anybody.
        self.assertFalse(os.path.exists(self.beside))
        self.assertNotIn("default", self.inspect("mathCHOP", "gain"))
        self.ok("check")
        self.assertEqual(self.ok("schema", "audit")["learning"]["answers_not_accepted"], 2)
        # What was reviewed is what is written: nobody is asked again, and TouchDesigner may be closed.
        self.runtime.close()
        w = self.ok("schema", "learn", "mathCHOP", "mathmixPOP", "--write")
        self.assertEqual((w["asked"], w["written"], w["diff"]), (0, self.beside, v["diff"]))
        self.assertFalse(os.path.exists(self.kept))
        # The lock pins the declarations that it saw.
        self.fails(4, "E401", "check")
        self.ok("lock")
        self.ok("check")
        self.assertEqual(self.inspect("mathCHOP", "gain")["default"], {"value": 1.0, "evidence": "Observed", "source": "a stand-in for TouchDesigner 2025.33550 Windows"})
        self.assertIn("default 1.0", subprocess.run([TDL, "schema", "show", "mathCHOP"], env=self.env, capture_output=True, text=True, check=True).stdout)
        after = self.ok("schema", "audit")
        for feature in ("parameters: default", "parameters: range", "inputs: number"):
            self.assertGreater(after["features"][feature]["supported"], before["features"][feature]["supported"], feature)
        self.assertEqual((after["learning"]["answers_in_use"], after["learning"]["operators_with_gaps"]), (2, before["learning"]["operators_with_gaps"] - 2))
        # The difference to the bare declarations is what was learned.
        bare = os.path.join(self.tmp, "bare.json")
        shutil.copy(os.path.join(self.schemas, "td-2025.33550-windows.declared.json"), bare)
        d = self.ok("schema", "diff", bare, "2025.33550-windows")["diff"]["changes"]
        self.assertEqual({c["class"] for c in d if c["change"] != "inputs"}, {"mathCHOP", "mathmixPOP"})
        # How many wires a class takes needs no operator, so it is known of the others as well.
        self.assertGreater(len(d), 500)

    def test_a_closed_menu_refuses_and_an_open_one_warns(self):
        self.learn("mathCHOP", "--write")
        self.edit_file("src/main.tdl", ":gain 2.0", ':gain 2.0 :chopop "ad"')
        self.fails(1, "E313", "check")
        self.edit_file("src/main.tdl", ':chopop "ad"', ":postoff -1.0")
        self.assertIn("mathCHOP.postoff is -1, but TouchDesigner keeps it at least 0", json.dumps(self.ok("check")["diagnostics"]))

    def test_only_what_the_program_uses(self):
        v = self.learn("--project-used", "--list")
        self.assertEqual((sorted(v["would_ask"]), self.made), (["constantCHOP", "mathCHOP", "nullCHOP"], []))
        self.assertEqual(self.learn("--project-used", "--brief")["learned"], 3)
        self.assertEqual({k for _, _, k in self.made} - {"baseCOMP"}, {"constantCHOP", "mathCHOP", "nullCHOP"})

    # ---- what is a fact

    def test_what_differs_from_one_operator_to_the_next_is_no_fact(self):
        n = iter(range(100))

        def made(o):
            if o.OPType != "mathCHOP":
                return
            i, p = next(n), {k: v.__dict__ for k, v in o._pars.items()}
            p["gain"].update(default=float(i), _val=float(i))
            p["preoff"].update(defaultMode=fake_td.ParMode.EXPRESSION, defaultExpr="me.time.rate")
            p["postoff"].update(_val=5.0)
            p["fromrange1"].update(max=float(i), clampMax=True)
            p["chopop"].update(menuNames=["off", "add%d" % i])
            p["chanop"].update(menuSource="op('x').par.y")
            p["scope"].update(default=o.name, _val=o.name)
            p["renameto"].update(default="C:/Users/somebody", _val="C:/Users/somebody")
            p["renamefrom"].update(default="of fake.toe", _val="of fake.toe")
            p["integer"].update(readOnly=bool(i % 2))

        td.hooks["made"] = made
        v = self.learn("mathCHOP", "--write")
        self.assertEqual((v["dynamic"], v["conflicts"]), ({"default": 5, "menu": 2, "range": 1, "read_only": 1}, []))
        for name in ("gain", "preoff", "postoff", "scope", "renamefrom"):
            p = self.inspect("mathCHOP", name)
            self.assertEqual((p["dynamic"], p.get("default")), (["default"], None), name)
        # Both operators have this one. It is left out because of what it says, and that is another reason.
        p = self.ok("schema", "inspect", "mathCHOP", "renameto")
        self.assertEqual((p["declared"]["filtered"], "dynamic" in p["declared"], p["declared"].get("default")), (["default"], False, None))
        self.assertEqual((p["states"]["default"], self.ok("schema", "inspect", "mathCHOP", "gain")["states"]["default"]), ("filtered", "dynamic"))
        self.assertNotIn("range", self.inspect("mathCHOP", "fromrange1"))
        for name in ("chopop", "chanop"):
            self.assertFalse(self.inspect("mathCHOP", name)["menu"]["closed"])
        with open(self.beside, encoding="utf-8") as f:
            text = f.read()
        self.assertNotIn("somebody", text)
        self.assertNotIn("fake.toe", text)

    def test_a_menu_is_complete_only_if_the_help_lists_the_same(self):
        words = {"chopop": lambda m: [*m, "acescg"], "chanop": lambda m: m[:-1], "match": lambda m: [*m, "Realtek (R) Audio"], "postop": lambda m: m[::-1]}

        def made(o):
            for n, f in words.items() if o.OPType == "mathCHOP" else ():
                p = o._pars[n].__dict__
                p.update(menuNames=f(p["menuNames"]), menuLabels=[x.upper() for x in f(p["menuNames"])])
                p.update(default=p["menuNames"][0], _val=p["menuNames"][0])
            if o.OPType == "lagCHOP":
                # The help lists nothing for either of them.
                o._pars["lagunit"].__dict__.update(menuNames=["samples", "frames", "seconds"], default="seconds", _val="seconds")
                o._pars["overshootunit"].__dict__.update(menuNames=["Left Speaker", "Right Speaker"], default="Left Speaker", _val="Left Speaker")

        td.hooks["made"] = made
        v = self.learn("mathCHOP", "lagCHOP", "--write")
        menu = lambda n, c="mathCHOP": self.inspect(c, n).get("menu")  # noqa: E731
        self.assertEqual({n: menu(n)["closed"] for n in words}, {"chopop": False, "chanop": False, "match": False, "postop": True})
        # The help of this parameter lacks it, and that of another one has it, so it is a word of TouchDesigner.
        self.assertIn("acescg", menu("chopop")["values"])
        self.assertEqual(menu("chopop")["labels"]["acescg"], "ACESCG")
        # An item that only the help names is none, and a person hears of it.
        self.assertNotIn("len", menu("chanop")["values"])
        self.assertEqual([c for c in v["settled"] if "chanop" in c], ['mathCHOP.chanop: a running TouchDesigner decides the menu; items that only Math_CHOP.htm names: "len"'])
        self.assertEqual((v["conflicts"], v["incomplete"]), ([], []))
        self.edit_file("src/main.tdl", ":gain 2.0", ':gain 2.0 :chanop "len"')
        self.assertIn("W311", json.dumps(self.ok("check")["diagnostics"]))
        self.assertNotIn("Realtek (R) Audio", menu("match")["values"])
        self.assertEqual((menu("lagunit", "lagCHOP")["values"], menu("lagunit", "lagCHOP")["closed"]), (["samples", "frames", "seconds"], False))
        self.assertEqual(self.inspect("lagCHOP", "overshootunit")["filtered"], ["default", "menu"])

    def test_an_earlier_answer_is_no_evidence_for_the_next_one(self):
        """Other declarations came beside the answers, as with files of the very build. A text keeps its suggestions only where the help lists all of them."""
        catalog = os.path.join(self.schemas, "td-2025.33550-windows.json")
        with open(catalog, encoding="utf-8") as f:
            c = json.load(f)
        menu = c["classes"]["dattoPOP"]["params"]["attr0outputscope"]["menu"]["values"]
        items = list(menu)

        def made(o):
            if o.OPType == "dattoPOP":
                o._pars["attr0outputscope"].__dict__.update(menuNames=list(items), menuLabels=list(items))

        td.hooks["made"] = made

        def answer():
            self.learn("dattoPOP", "--again", "--write")
            with open(self.beside, encoding="utf-8") as f:
                return json.load(f)["classes"]["dattoPOP"]["params"]["attr0outputscope"].get("menu")

        self.assertEqual(answer(), items)
        menu.remove("Tex.i01")
        with open(catalog.replace(".json", ".declared.json"), "w", encoding="utf-8") as f:
            json.dump(c, f)
        self.assertIsNone(answer())

    def test_a_declaration_stays_where_touchdesigner_says_something_else(self):
        def made(o):
            if o.OPType == "mathCHOP":
                o._pars["gain"].__dict__.update(isFloat=False, isInt=True, default=3, _val=3)
                o.minInputs = 3
            if o.OPType == "noiseTOP":
                o._pars["offset"].__dict__.update(default=0.75, _val=0.75)

        td.hooks["made"] = made
        v = self.learn("mathCHOP", "noiseTOP", "--write")
        self.assertIn("mathCHOP.gain: a running TouchDesigner says ParInt, declared is ParFloat", v["conflicts"])
        # The default stood only in the help, so it gives way.
        self.assertIn("noiseTOP.offset: a running TouchDesigner decides the default: 0.75; the help says 0.5", v["settled"])
        self.assertEqual(len(v["conflicts"]), 1)
        gain, offset = self.inspect("mathCHOP", "gain"), self.inspect("noiseTOP", "offset")
        self.assertEqual((gain["type"], gain.get("default"), offset["default"]["value"]), ("ParFloat", None, 0.75))
        # How many wires fit is nothing that somebody else decides, so the answer counts.
        self.assertEqual((v["contradicts_reviewed"], self.ok("schema", "inspect", "mathCHOP")["declared"]["inputs"]["value"]), ([], [3, 9999]))
        a = self.ok("schema", "audit")
        self.assertEqual((a["features"]["parameters: type"]["conflicting"], a["features"]["inputs: number"]["conflicting"]), (2, 0))
        self.assertEqual(a["contradicts_reviewed"], v["contradicts_reviewed"])
        # The conflict is one of an operator that was asked, and inspection says the same.
        self.assertEqual((a["facts"]["observed"]["types"]["conflicting"], a["facts"]["not_observed"]["types"]["conflicting"]), (1, 1))
        self.assertEqual(self.ok("schema", "inspect", "mathCHOP", "gain")["states"]["type"], "conflicting")
        self.assertIn("gain", json.dumps(self.ok("schema", "conflicts")["unresolved"]))

    def test_the_answers_of_another_build_never_get_in(self):
        app = td.app
        self.addCleanup(setattr, td, "app", app)
        td.app = fake_td.types.SimpleNamespace(**{**vars(app), "build": "2025.40000"})
        seen = self.calls()
        self.fails(4, "the host runs build 2025.40000", "schema", "learn", "mathCHOP", "--write")
        td.app = fake_td.types.SimpleNamespace(**{**vars(app), "osName": "macOS"})
        self.fails(4, "the host runs on macOS", "schema", "learn", "mathCHOP", "--write")
        self.assertEqual((seen, self.made, os.path.exists(self.kept), os.path.exists(self.beside)), ([], [], False, False))
        td.app = app
        self.learn("mathCHOP", "--write")
        mac = os.path.join(self.schemas, "td-2025.33550-macos-arm64")
        shutil.copy(mac + ".json", mac + ".declared.json")
        os.rename(self.beside, mac + ".learned.json")
        sources = self.ok("--catalog", "2025.33550-macos-arm64", "schema", "audit")["learning"]["sources"]
        self.assertEqual(sources["state"], "unusable")
        self.assertIn("the answers beside the catalog come from TouchDesigner 2025.33550 Windows", sources["why"])
        # The catalog itself holds none of them.
        self.ok("--catalog", "2025.33550-macos-arm64", "check")

    # ---- what is made, and that it goes

    def test_operators_that_may_do_something_are_not_made(self):
        v = self.learn("--missing", "--list")
        self.assertEqual(self.made, [])
        skipped = v["skipped"]
        for name in ("moviefileinTOP", "audiodeviceinCHOP", "oscinDAT", "webDAT", "executeDAT", "scriptCHOP", "glslTOP", "engineCOMP", "mouseoutCHOP", "sharedmeminTOP"):
            self.assertIn(name, skipped["needs_approval"])
        self.assertIn("renderTOP", skipped["by_name"])
        self.learn("--missing", "--brief")
        self.assertEqual({k for _, _, k in self.made} - {"baseCOMP"}, set(v["would_ask"]) - {"baseCOMP"})
        self.made.clear()
        # Naming one is enough where only nobody has tried, and not where something speaks against it.
        d = self.fails(3, "E731", "schema", "learn", "renderTOP", "moviefileinTOP")
        self.assertIn("tdl schema learn renderTOP moviefileinTOP --approve create:moviefileinTOP", json.dumps(d))
        self.assertEqual(self.made, [])
        self.assertEqual(self.learn("renderTOP", "moviefileinTOP", "--approve", "create:moviefileinTOP")["learned"], 2)
        self.fails(2, "approves nothing", "schema", "learn", "nullCHOP", "--approve", "moviefileinTOP")

    def test_nothing_else_is_touched_and_nothing_stays(self):
        self.sync()
        before = self.everything()
        # A request that never ended left something, and somebody switched cooking on.
        self.learn("nullCHOP")
        td.op(PROBE).create("noiseTOP", "probe1")
        td.op(PROBE).allowCooking = True
        self.made.clear()
        self.learn("glslTOP", "geometryCOMP", "mathCHOP", "--approve", "create:glslTOP")
        self.assertEqual(len(self.made), 6)
        self.assertEqual({(home, cooking) for home, cooking, _ in self.made}, {(PROBE, False)})
        self.assertEqual((self.everything(), self.left_over()), (before, []))
        self.settled()

    def test_an_operator_that_fails_is_removed_and_reported_once(self):
        def made(o):
            if o.OPType == "mathCHOP":
                raise td.tdError("broken")

        td.hooks["made"] = made
        v = self.learn("mathCHOP", "nullCHOP")
        self.assertEqual((v["learned"], list(v["failed"]), self.left_over()), (1, ["mathCHOP"], []))
        self.made.clear()
        self.assertEqual(self.learn("mathCHOP", "nullCHOP")["asked"], 0)
        self.assertEqual(self.made, [])
        td.hooks.pop("made")
        self.assertEqual(self.learn("mathCHOP", "nullCHOP", "--again")["learned"], 2)

    def test_a_question_that_this_build_refuses_costs_only_its_answer(self):
        def refuse(p):
            raise td.tdError("only for custom parameters")

        for name in ("parGroup", "sequence"):
            whole = getattr(fake_td.Par, name)
            setattr(fake_td.Par, name, property(refuse))
            self.addCleanup(setattr, fake_td.Par, name, whole)
        v = self.learn("mathCHOP", "constantCHOP")
        self.assertEqual((v["learned"], v["failed"], v["conflicts"]), (2, {}, []))

    def test_real_answers_about_menus_arrive_whole_and_are_kept_as_far_as_they_are_facts(self):
        with open(os.path.join(os.path.dirname(__file__), "../fixtures/bridge/menus.json"), encoding="utf-8") as f:
            cases = json.load(f)["cases"]
        for c in cases:
            kind, name = c["of"].split(".")

            def made(o, c=c, kind=kind, name=name):
                if o.OPType == kind:
                    o._pars[name].__dict__.update(menuNames=c["names"], menuLabels=c.get("labels", c["names"]), default=c["default"], _val=c["default"])

            td.hooks["made"] = made
            service = self.runtime.listener._server.service.calls
            real, raw = service["tdl_classes"], []
            service["tdl_classes"] = lambda a, real=real, raw=raw: raw.append(real(a)) or raw[-1]
            with self.subTest(c["of"], default=c["default"]):
                # A component that nobody asked for may need a yes.
                self.learn(kind, "--again", "--write")
                p = next(r for r in raw if "classes" in r)["classes"][kind]["params"][name]
                self.assertEqual((p.get("menu") or None, p["default"], p["varies"]), (c["names"] or None, c["default"], []))
                with open(self.beside, encoding="utf-8") as f:
                    kept = json.load(f)["classes"][kind]["params"][name]
                # Somebody saw menus with numbers in 2025.33230, and this stand-in is another build.
                self.assertNotIn("numbers", kept)
                keeps = {k: v for k, v in c["keeps"].items() if k != "numbers"}
                self.assertEqual({k: kept[k] for k in ("menu", "menu_labels", "default", "varies", "filtered") if k in kept}, keeps)
            service["tdl_classes"] = real

    # ---- the preview and the catalog that `--write` makes

    def previewed(self, *names):
        """What a preview says would change, and what did change in the catalog that is loaded after `--write`."""
        old = tempfile.mkdtemp(dir=self.tmp)
        shutil.copytree(self.schemas, old, dirs_exist_ok=True)
        preview = self.learn(*names, "--again")
        self.learn(*names, "--again", "--write")
        return preview, self.ok("schema", "diff", os.path.join(old, "td-2025.33550-windows.json"), "2025.33550-windows")["diff"]

    def borders(self, **more):
        """Another answer about the four parameters whose declared type no file defines, so that only answers do."""

        def made(o):
            for n in ("borderl", "borderr", "borderb", "bordert") if o.OPType == "layoutTOP" else ():
                o._pars[n].__dict__.update(more)

        td.hooks["made"] = made

    def test_a_preview_is_what_the_catalog_becomes(self):
        for _ in range(2):
            preview, diff = self.previewed("mathCHOP", "noiseTOP", "constantCHOP")
            self.assertEqual(preview["changes"], diff["counts"]["changes"])
            self.assertEqual((preview["conflicts"], diff["type_changes"]), ([], []))
        # The second time nothing is new.
        self.assertEqual(preview["changes"], {})

    def test_a_preview_judges_a_changed_type_by_the_new_answers(self):
        """Only answers define this type. The earlier one is replaced, so it is no declaration that the new one contradicts."""
        self.learn("layoutTOP", "--write")
        self.borders(isFloat=False, isInt=True, default=0, _val=0)
        preview, diff = self.previewed("layoutTOP")
        self.assertEqual((preview["conflicts"], preview["changes"]), ([], diff["counts"]["changes"]))
        self.assertEqual((preview["type_changes"], len(diff["type_changes"])), (diff["type_changes"], 1))

    def test_a_preview_names_a_type_that_gets_a_meaning(self):
        """The answer about one operator gives a type to the margins of every panel."""
        preview, diff = self.previewed("layoutTOP")
        self.assertEqual((preview["type_changes"], len(diff["type_changes"])), (diff["type_changes"], 1))

    def test_an_operator_that_cannot_be_destroyed_takes_the_component_with_it(self):
        def made(o):
            if o.OPType == "mathCHOP":
                o.destroy = lambda: 1 / 0

        td.hooks["made"] = made
        whole = fake_td.OP.destroy

        def destroy(o):
            if o.path == PROBE:
                o._kids.clear()
            whole(o)

        fake_td.OP.destroy = destroy
        self.addCleanup(setattr, fake_td.OP, "destroy", whole)
        self.learn("mathCHOP")
        self.assertIsNone(td.op(PROBE))

    def test_a_broken_connection_costs_no_answer(self):
        service = self.runtime.listener._server.service.calls
        real, count = service["tdl_classes"], []

        def breaks(a):
            if "names" not in a:
                return real(a)
            count.append(a["names"])
            v = real(a)
            if len(count) > 2:
                raise ConnectionError("the network went away")
            return v

        service["tdl_classes"] = breaks
        self.runtime.settings.limits["detail_ms"] = 10000
        v = self.fails(2, "operators are answered and kept", "schema", "learn", "--missing")
        self.assertIn("16 of", json.dumps(v))
        self.assertEqual(self.left_over(), [])
        done = set(count[0] + count[1])
        service["tdl_classes"] = real
        seen = self.calls()
        self.assertEqual(self.learn("--missing", "--brief")["answered_before"], 16)
        self.assertEqual(done & {n for a in seen for n in a["names"]}, set())

    def test_a_request_that_takes_too_long_cleans_up_and_goes_on_later(self):
        self.install(limits={"request_ms": 300})
        slow = [True]
        td.hooks["made"] = lambda o: time.sleep(0.5) if o.OPType == "mathCHOP" and slow else None
        self.fails(2, "0 of 2 operators are answered and kept", "schema", "learn", "mathCHOP", "nullCHOP")
        self.assertEqual(self.left_over(), [])
        slow.clear()
        self.assertEqual(self.learn("mathCHOP", "nullCHOP")["learned"], 2)

    def test_one_request_stops_when_its_time_is_over(self):
        self.runtime.settings.limits["detail_ms"] = 0
        seen = self.calls()
        self.assertEqual(self.learn("mathCHOP", "nullCHOP", "constantCHOP")["learned"], 3)
        self.assertEqual([len(a["names"]) for a in seen], [3, 2, 1])

    # ---- findings of the review

    def newer(self, **more):
        """A class that the catalog lacks, as in a newer build."""
        fake_td.CLASSES["futuredeviceCHOP"] = {"family": "CHOP", "params": {"active": {"type": "ParToggle", "style": "Toggle", "page": "Future"}}, **more}
        self.addCleanup(fake_td.CLASSES.pop, "futuredeviceCHOP")

    def kinds(self):
        return sorted({k for _, _, k in self.made} - {"baseCOMP"})

    def test_a_class_that_the_catalog_lacks_is_not_made_on_another_build(self):
        self.newer()
        app = td.app
        self.addCleanup(setattr, td, "app", app)
        td.app = fake_td.types.SimpleNamespace(**{**vars(app), "build": "2025.40000"})
        for args in ([], ["--list"], ["futuredeviceCHOP"], ["beatfinderCHOP", "--list"]):
            self.fails(4, "the host runs build 2025.40000", "schema", "learn", *args)
            self.assertEqual(self.kinds(), [], args)

    def test_without_names_only_plugins_of_the_project_are_made(self):
        self.newer()
        v = self.learn("--list")
        self.assertEqual({c["class"]: c["in_use"] for c in v["custom"]}, {"beatfinderCHOP": False, "futuredeviceCHOP": False})
        v = self.learn()
        self.assertEqual((v["learned"], sorted(v["by_name"]), self.kinds()), ([], ["beatfinderCHOP", "futuredeviceCHOP"], []))
        self.assertIn("tdl schema learn beatfinderCHOP futuredeviceCHOP", v["next"])
        td.op("/project1").create("beatfinderCHOP", "mine")
        self.made.clear()
        self.assertEqual([c["class"] for c in self.learn()["learned"]], ["beatfinderCHOP"])
        self.assertEqual(self.kinds(), ["beatfinderCHOP"])
        # Naming one is a yes. Once its parameters are known and speak against it, that is not enough any more.
        self.made.clear()
        self.assertEqual([c["class"] for c in self.learn("futuredeviceCHOP")["learned"]], ["futuredeviceCHOP"])
        self.made.clear()
        self.assertIn("--approve create:futuredeviceCHOP", json.dumps(self.fails(3, "E731", "schema", "learn", "futuredeviceCHOP")))
        self.assertEqual(self.kinds(), [])
        self.learn("futuredeviceCHOP", "--approve", "create:futuredeviceCHOP")
        self.assertEqual(self.kinds(), ["futuredeviceCHOP"])

    def test_a_learned_limit_stops_no_command_that_check_allows(self):
        self.learn("mathCHOP", "--write")
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 2.0 :postoff -1.0")
        self.assertIn("W324", json.dumps(self.ok("check")["diagnostics"]))
        r = subprocess.run([TDL, "--project", self.dir, "build", "--emit", "tdxn"], env=self.env, capture_output=True, text=True)
        self.assertEqual((r.returncode, "E313" in r.stdout), (0, False), r.stdout[:500])

    def test_a_list_that_grows_with_a_device_or_a_file_stays_open(self):
        """The help lists what a new operator offers, and says that a camera or a file adds more."""
        for n, p in (("orbbecTOP", "depthres"), ("gltfinCOMP", "scene"), ("textCOMP", "formatting")):
            self.learn(n, "--approve", "create:" + n, "--write")
            menu = self.inspect(n, p)["menu"]
            self.assertEqual((menu["evidence"], menu["closed"]), ("Observed", False), n)
        self.source('(let [d (td/orbbecTOP :id "d" :depthres "1024x1024")] (outputs :d d))')
        self.assertIn("W311", json.dumps(self.ok("check")["diagnostics"]))
        # Others of the same operator are fixed lists, and so are those of one that is only made when somebody names it.
        self.assertTrue(self.inspect("orbbecTOP", "depthalignmode")["menu"]["closed"])
        self.learn("renderTOP", "--write")
        self.assertTrue(self.inspect("renderTOP", "cullface")["menu"]["closed"])

    def test_the_bridge_makes_nothing_without_a_yes(self):
        call, session = self.runtime.listener._server.service.calls["tdl_classes"], self.runtime.host.session
        for more in ({}, {"detail": True}, {"detail": True, "approvals": ["create:nullCHOP"]}):
            said = []

            def ask(more=more, said=said):
                try:
                    said.append(call(dict({"session": session, "names": ["audiodeviceinCHOP"]}, **more)))
                except Exception as e:  # noqa: BLE001 - the text is compared below
                    said.append(str(e))

            t = threading.Thread(target=ask)
            t.start()
            while t.is_alive():
                td.frame()
            self.assertIn("create:audiodeviceinCHOP", str(said[0]))
        self.assertEqual(self.kinds(), [])
        self.learn("moviefileinTOP", "--approve", "create:moviefileinTOP")
        self.assertIn("makes moviefileinTOP", "\n".join(self.runtime.lines))

    def test_a_question_without_an_answer_is_not_repeated(self):
        self.write_file("tdl.toml", re.sub("(?m)^timeout_ms.*\n", "", self.read_file("tdl.toml")).replace("[target.stage.host]", "[target.stage.host]\ntimeout_ms = 1000"))
        td.hooks["made"] = lambda o: time.sleep(1.5) if o.OPType == "moviefileinTOP" else None
        seen = self.calls()
        self.tdl("schema", "learn", "moviefileinTOP", "nullCHOP", "--approve", "create:moviefileinTOP")
        end = time.monotonic() + 5
        while time.monotonic() < end:
            td.frame()
            time.sleep(0.01)
        self.assertEqual([a["names"] for a in seen if "moviefileinTOP" in a["names"]], [["moviefileinTOP"]])

    def test_a_class_that_never_answers_does_not_block_the_others(self):
        service = self.runtime.listener._server.service.calls
        real, seen = service["tdl_classes"], []

        def crashes(a):
            if "names" not in a:
                return real(a)
            seen.append(a["names"])
            if "compositeCHOP" in a["names"]:
                raise ConnectionError("gone")
            return real(a)

        service["tdl_classes"] = crashes
        self.runtime.settings.limits["detail_ms"] = 10000
        self.fails(2, "one by one", "schema", "learn", "--missing", "--brief")
        self.fails(2, "compositeCHOP", "schema", "learn", "--missing", "--brief")
        self.assertEqual(seen[-1], ["compositeCHOP"])
        v = self.learn("--missing", "--brief")
        self.assertIn("compositeCHOP", v["skipped"]["by_name"])
        self.assertEqual(self.learn("--missing", "--brief")["asked"], 0)
        service["tdl_classes"] = real
        self.assertEqual(self.learn("compositeCHOP")["learned"], 1)

    def test_a_failure_takes_no_answer_away(self):
        self.learn("mathCHOP", "nullCHOP", "--write")
        td.hooks["made"] = lambda o: 1 / 0 if o.OPType == "mathCHOP" else None
        before = self.inspect("mathCHOP", "gain")
        v = self.learn("mathCHOP", "nullCHOP", "--again", "--write")
        self.assertEqual((list(v["failed"]), self.inspect("mathCHOP", "gain")), (["mathCHOP"], before))
        with open(self.beside, encoding="utf-8") as f:
            self.assertNotIn("failed", json.load(f))

    # ---- classes that TouchDesigner has and does not list

    def test_a_class_that_nobody_can_create_is_made_out_of_another_operator(self):
        self.sync()
        before = self.everything()
        self.made.clear()
        v = self.learn("pitchCHOP", "--write")
        self.assertEqual((v["learned"], v["failed"], self.left_over()), (1, {}, []))
        self.assertEqual((self.made, self.everything()), ([(PROBE, False, "pitchCHOP"), (PROBE, False, "nullCHOP")] * 2, before))
        k = self.inspect("pitchCHOP")
        self.assertEqual((k["inputs"]["evidence"], k["observed"]["outputs"]), ("Observed", 1))
        # What both have keeps the value of the operator before, so nobody knows with what a new one starts.
        shared = {n for n in fake_td.CLASSES["pitchCHOP"]["params"] if n in fake_td.CLASSES["nullCHOP"]["params"]}
        own = [n for n, p in k["params"].items() if n not in shared and p.get("default", {}).get("evidence") == "Observed"]
        self.assertTrue(shared and own)
        for n in shared:
            self.assertNotEqual(k["params"][n].get("default", {}).get("evidence"), "Observed", n)
            self.assertIn("default", k["params"][n]["dynamic"])
        # The same question gives the same answer, and it replaces nothing else.
        files = [open(os.path.join(self.schemas, "td-2025.33550-windows%s.json" % e), encoding="utf-8").read() for e in ("", ".learned")]
        self.assertEqual(self.learn("pitchCHOP", "--again", "--write")["changes"], {})
        self.assertEqual([open(os.path.join(self.schemas, "td-2025.33550-windows%s.json" % e), encoding="utf-8").read() for e in ("", ".learned")], files)
        # `check` says it, and no plan asks for approvals of something that cannot be made.
        self.source('(let [p (td/pitchCHOP :id "p")] (outputs :v p))')
        self.ok("lock")
        self.assertEqual([(d["code"], d["fixes"][0]["message"][:21]) for d in self.ok("check")["diagnostics"]], [("W327", "use another operator.")])
        self.made.clear()
        for command in ("plan", "send"):
            self.fails(4, "refuses to make a new one", command)
        self.assertEqual((self.made, self.everything()), ([], before))
        known = lambda n: self.ok("schema", "inspect", n)["can_be_created"]  # noqa: E731
        self.learn("nullCHOP", "--write")
        self.ok("lock")
        self.assertEqual([known(n) for n in ("pitchCHOP", "nullCHOP", "webDAT")], [False, True, None])

    def test_where_nobody_tried_the_bridge_still_refuses(self):
        self.sync()
        before = self.everything()
        self.source('(let [p (td/pitchCHOP :id "p")] (outputs :v p))')
        self.assertEqual(self.ok("check")["diagnostics"], [])
        self.assertIn("cannot create a pitchCHOP", json.dumps(self.tdl("send", *approving(self.plan()["approvals_missing"]))[1]))
        self.assertEqual(self.everything(), before)

    def test_an_unlisted_class_that_can_be_created_is_no_refused_one(self):
        fake_td.UNLISTED.discard("pitchCHOP")
        self.addCleanup(fake_td.UNLISTED.add, "pitchCHOP")
        families = type(td).families
        self.addCleanup(setattr, type(td), "families", families)
        type(td).families = property(lambda s: {f: [t for t in v if t.__name__ != "pitchCHOP"] for f, v in families.fget(s).items()})
        self.made.clear()
        self.learn("pitchCHOP", "--write")
        self.assertEqual((self.kinds(), self.ok("schema", "inspect", "pitchCHOP")["can_be_created"]), (["pitchCHOP"], True))

    def test_such_an_operator_goes_also_after_a_failure(self):
        def fail(o, t):
            raise td.tdError("it stays what it is")

        td.hooks["change"] = fail
        v = self.learn("pitchCHOP", "nullCHOP")
        self.assertEqual((v["learned"], list(v["failed"]), self.left_over()), (1, ["pitchCHOP"], []))
        self.assertIn("it stays what it is", v["failed"]["pitchCHOP"])
        td.hooks.pop("change")
        self.assertEqual(self.learn("pitchCHOP", "--again")["learned"], 1)

    def test_neither_way_leads_around_an_approval_or_an_unsupported_class(self):
        self.fails(3, "create:webDAT", "schema", "learn", "webDAT")
        self.assertEqual(self.made, [])
        self.assertEqual(self.learn("webDAT", "--approve", "create:webDAT")["learned"], 1)
        self.made.clear()
        v = self.learn("svgTOP", "--approve", "create:svgTOP")
        self.assertIn("does not support a svgTOP", v["failed"]["svgTOP"])
        self.assertEqual((v["learned"], self.made), (0, []))

    # ---- what needs no operator

    def test_the_numbers_of_inputs_survive_when_no_operator_answers(self):
        td.hooks["change"] = lambda o, t: 1 / 0
        v = self.learn("pitchCHOP", "--write")
        self.assertEqual((v["learned"], list(v["failed"]), "written" in v), (0, ["pitchCHOP"], True))
        k = self.inspect("switchTOP")
        self.assertEqual((k["inputs"]["evidence"], "observed" in k, self.ok("schema", "audit")["learning"]["sources"]), ("Observed", False, {"state": "consistent"}))
        # Nothing new the second time.
        td.hooks.pop("change")
        self.assertEqual(self.learn("pitchCHOP", "--write")["asked"], 0)

    def test_waiting_numbers_survive_a_lost_connection_and_an_older_bridge(self):
        service = self.runtime.listener._server.service.calls
        real = service["tdl_classes"]
        self.addCleanup(service.__setitem__, "tdl_classes", real)

        def breaks(a):
            if "names" in a:
                raise ConnectionError("the network went away")
            return real(a)

        service["tdl_classes"] = breaks
        self.fails(2, "0 of 1 operators are answered and kept", "schema", "learn", "nullCHOP", "--write")
        with open(self.kept, encoding="utf-8") as f:
            self.assertGreater(len(json.load(f)["counted"]), 500)
        service["tdl_classes"] = lambda a: {k: x for k, x in real(a).items() if k != "inputs"}
        self.learn("nullCHOP", "--write")
        self.assertEqual(self.inspect("switchTOP")["inputs"]["evidence"], "Observed")

    def test_the_numbers_of_inputs_come_without_an_operator(self):
        asked, never, comp = "nullCHOP", ("moviefileinTOP", "pitchCHOP", "switchTOP"), "containerCOMP"
        v = self.learn(asked)
        self.assertGreater(v["counted_inputs"], 500)
        self.assertEqual({r["of"].split(".")[0] for r in v["diff"]}, {asked})
        self.assertEqual({k for _, _, k in self.made} - {"baseCOMP"}, {asked})
        self.learn(asked, "--write")
        for n in never:
            k = self.inspect(n)
            self.assertEqual((k["inputs"]["value"], k["inputs"]["evidence"], "observed" in k), (list(fake_td.wires(n)), "Observed", False), n)
        self.assertNotIn("inputs", self.inspect(comp))
        # Which plugins this computer has stands nowhere, also if a bridge says it.
        said = self.runtime.host.classes(1000)
        self.assertIn("beatfinderCHOP", said["families"]["CHOP"])
        self.assertNotIn("beatfinderCHOP", said["inputs"])
        # An older bridge does not say them. What is known stays.
        service = self.runtime.listener._server.service.calls
        real = service["tdl_classes"]
        self.addCleanup(service.__setitem__, "tdl_classes", real)
        service["tdl_classes"] = lambda a: dict(real(a), **({} if "names" in a else {"inputs": {"beatfinderCHOP": [0, 1], "switchTOP": list(fake_td.wires("switchTOP"))}}))
        self.learn("mathCHOP", "--write")
        with open(self.beside, encoding="utf-8") as f:
            self.assertNotIn("beatfinderCHOP", f.read())
        service["tdl_classes"] = lambda a: {k: x for k, x in real(a).items() if k != "inputs"}
        self.assertEqual(self.learn("constantCHOP", "--write")["learned"], 1)
        self.assertEqual(self.inspect("switchTOP")["inputs"]["evidence"], "Observed")

    def test_a_leftover_that_cannot_be_destroyed_spoils_no_answer(self):
        self.learn("nullCHOP")
        td.op(PROBE).create("noiseTOP", "probe1").destroy = lambda: 1 / 0
        whole = fake_td.OP.destroy

        def destroy(o):
            if o.path == PROBE:
                o._kids.clear()
            whole(o)

        fake_td.OP.destroy = destroy
        self.addCleanup(setattr, fake_td.OP, "destroy", whole)
        v = self.learn("mathCHOP")
        self.assertEqual((v["learned"], v["failed"], self.left_over()), (1, {}, []))

    # ---- old and new

    def test_only_learning_asks_touchdesigner(self):
        listener = self.runtime.listener
        self.learn("mathCHOP", "--write")
        self.learn("nullCHOP")
        before = dict(listener.counts)
        self.ok("lock")
        for args in (["check"], ["build"], ["explain", "main/scale1"], ["schema", "inspect", "mathCHOP", "gain"], ["schema", "find", "blur"], ["schema", "audit"],
                     ["schema", "diff", "2025.33550-macos-arm64", "--brief"], ["schema", "conflicts"], ["schema", "counts"], ["schema", "list"],
                     ["schema", "learn", "--missing", "--list"], ["schema", "learn", "nullCHOP"]):  # fmt: skip
            self.ok(*args)
        subprocess.run([TDL, "--project", self.dir, "schema", "show", "mathCHOP", "--all"], env=self.env, check=True, capture_output=True)
        self.edit()
        self.assertEqual(listener.counts, before)
        self.learn("constantCHOP")
        self.assertGreater(listener.counts["requests"], before["requests"])

    def edit(self):
        """Opens the program in the editor, points at a parameter and asks for suggestions."""
        path = os.path.join(self.dir, "src/main.tdl")
        text, uri = self.read_file("src/main.tdl"), "file://" + path.replace(" ", "%20").replace("ü", "%C3%BC")
        line = next(i for i, x in enumerate(text.split("\n")) if ":gain" in x)
        at = {"textDocument": {"uri": uri}, "position": {"line": line, "character": text.split("\n")[line].index(":gain") + 2}}
        say = [
            {"id": 1, "method": "initialize", "params": {"capabilities": {}, "rootUri": None}}, {"method": "initialized", "params": {}},
            {"method": "textDocument/didOpen", "params": {"textDocument": {"uri": uri, "languageId": "tdl", "version": 1, "text": text}}},
            {"id": 2, "method": "textDocument/hover", "params": at}, {"id": 3, "method": "textDocument/completion", "params": at},
            {"id": 4, "method": "shutdown"}, {"method": "exit"},
        ]  # fmt: skip
        body = [json.dumps(dict(m, jsonrpc="2.0")).encode() for m in say]
        r = subprocess.run([TDL, "lsp"], input=b"".join(b"Content-Length: %d\r\n\r\n%s" % (len(b), b) for b in body), env=self.env, capture_output=True, timeout=60)
        self.assertIn("as TouchDesigner tells", r.stdout.decode())


if __name__ == "__main__":
    unittest.main()
