"""Components hold operators: what goes into them, how they are wired, updated, removed, sorted and looked at."""
import json
import os
import shutil
import unittest

from rig import ROOT, td
from scenes import Scenes

WALK = """  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        leg (component
              (let [own (td/nullCHOP :id "own" :inputs [clock])
                    joint (td/nullCOMP :id "joint" :parentxformsrc "specify" :parentobject (ref base))
                    knee (td/mathCHOP :id "knee" :inputs [own] :gain GAIN)]
                knee))
        out (td/nullCHOP :id "out" :inputs [leg])]
    (outputs :v out))"""


class Components(Scenes):
    def walk(self, gain="2.0", **swap):
        self.source(WALK.replace("GAIN", gain).replace("(let [clock", "(let [base (td/nullCOMP :id \"base\")\n        clock", 1))

    def test_operators_live_inside_and_survive_an_update(self):
        self.walk()
        self.sync()
        self.assertEqual(sorted(o.name for o in self.inside()), ["base", "clock", "leg", "out"])
        self.assertEqual(sorted(o.name for o in self.op("leg").children), ["in_clock", "joint", "knee", "out_knee", "own"])
        # TouchDesigner looks up an operator parameter from the network that holds it.
        self.assertEqual(self.op("leg/joint").par.parentobject.val, "../base")
        # The boxes are wired, and the value arrives through them.
        self.assertEqual([w[0].name for w in self.op("leg")._row()], ["clock"])
        self.assertEqual([(w[0].name, w[1]) for w in self.op("out")._row()], [("leg", 0)])
        self.assertEqual(self.op("out")._value(), 1.0)
        self.settled()
        knee = self.op("leg/knee").id
        self.walk("3.0")
        self.assertEqual([(o["kind"], o["id"], o["after"]) for o in self.sync()], [("SetParam", "main/leg/@/knee", 3)])
        self.assertEqual(self.op("leg/knee").id, knee)
        self.settled()
        td.reopen()
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.settled()

    def test_a_direct_reference_needs_no_operators_on_the_way(self):
        body = """  (let [score (component {:bus (td/constantCHOP :id "bus" :const0value 2.0)})
        stage (component (component :id "deep" (let [pick (td/selectCHOP :id "pick" :chops (%s (get score :bus)))
                                                     end (td/nullCHOP :id "end" :inputs [pick])] end)))]
    (outputs :v stage))"""
        inside = lambda: sorted(o.name for o in self.op("stage/deep").children)
        self.source(body % "ref")
        self.sync()
        self.assertEqual(self.op("stage/deep/pick").par.chops.val, "in_score_bus")
        self.assertIn("in_score_bus", inside())
        self.op("stage/deep/end").nodeX = 777
        pick = self.op("stage/deep/pick").id
        self.source(body % "direct")
        self.approve_all()
        self.assertEqual(self.op("stage/deep/pick").par.chops.val, "../../score/bus")
        self.assertEqual((self.op("stage/deep/pick").id, self.op("stage/deep/end").nodeX), (pick, 777))
        self.assertNotIn("in_score_bus", inside())
        self.assertEqual(sorted(o.name for o in self.op("score").children), ["bus"])
        self.settled()
        # A person renames the source, and TouchDesigner writes the new name into the parameter. That is no edit of the parameter.
        self.op("score/bus").name = "tempo"
        self.op("stage/deep/pick").par.chops.val = "../../score/tempo"
        self.settled()
        self.ok("sync", "pull")
        self.ok("sync", "release", "main/score/@/bus", "name")
        self.assertEqual([o["kind"] for o in self.sync()], ["RenameNode"])
        self.assertEqual(self.op("stage/deep/pick").par.chops.val, "../../score/bus")
        self.settled()

    def test_connectors_may_change_their_order(self):
        body = """  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0) c (td/constantCHOP :id "c" :const0value 4.0)
        box (component (let [x (td/nullCHOP :id "x" :inputs [%s]) y (td/nullCHOP :id "y" :inputs [%s])] {:x x :y y}))
        p (td/nullCHOP :id "p" :inputs [(get box :%s)]) q (td/nullCHOP :id "q" :inputs [(get box :%s)])]
    (outputs :p p :q q))"""
        for row in (("a", "b", "x", "y"), ("b", "a", "x", "y"), ("c", "b", "y", "x"), ("b", "c", "y", "y"), ("a", "b", "x", "y")):
            value = dict(a=1.0, b=2.0, c=4.0)
            inner = dict(x=value[row[0]], y=value[row[1]])
            self.source(body % row)
            self.approve_all()
            self.assertEqual((self.op("p")._value(), self.op("q")._value()), (inner[row[2]], inner[row[3]]), row)
            self.settled()

    def test_a_change_by_hand_inside_is_seen(self):
        self.walk()
        self.sync()
        self.op("leg/knee").par.gain.val = 5.0
        self.assertEqual(self.plan()["operations"], [])
        self.assertIn("main/leg/@/knee", self.ok("sync", "pull")["overrides"]["fields"])

    def test_removal_takes_the_contents_first_and_spares_foreign_work(self):
        self.walk()
        self.sync()
        mine = self.op("leg").create("nullCHOP", "mine")
        self.source('  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)]\n    (outputs :v clock))')
        code, v = self.tdl("plan", "--out", self.change)
        self.assertIn("E731", json.dumps(v))
        self.assertNotEqual(code, 0)
        mine.destroy()
        self.approve_all()
        self.assertEqual([o.name for o in self.inside()], ["clock"])

    def test_components_of_other_classes_hold_operators(self):
        self.scene()
        self.sync()
        self.settled()
        stage, ball, shape = (self.op(n) for n in ("stage", "stage/ball", "stage/ball/shape"))
        self.assertEqual([o.OPType for o in (stage, ball, shape)], ["containerCOMP", "geometryCOMP", "sphereSOP"])
        self.assertEqual((stage.par.w.val, ball.par.scale.expr, ball.par.ry.expr), (640, "me.par.Lift", "op('in_spin')[0]"))
        self.assertEqual((shape.par.radx.expr, self.op("stage/view").par.geometry.val), ("parent(3).par.Size", "ball"))
        self.assertEqual([c.owner.name for c in self.op("look").inputConnectors[0].connections], ["stage"])
        # What TouchDesigner puts into a new Geometry COMP is there, stays, and is reported.
        self.assertIn("stage/ball/torus1 was put there by TouchDesigner", json.dumps(self.plan()["notes"]))
        v = self.ok("verify", "look")
        self.assertEqual((v["network_is_the_program"], v["not_in_the_program"]), (True, [{"name": "stage/ball/torus1", "class": "torusSOP", "from": "TouchDesigner", "drawn": True}]))
        # A change reaches the objects that are there, in both networks.
        ids = [o.id for o in (stage, ball, shape)]
        ball.par.Lift.val = 1.5
        self.scene("800", "2.0")
        self.assertEqual(sorted((o["id"], o["field"]) for o in self.sync()), [("main/stage/@", "w"), ("main/stage/@/ball/@", "tx")])
        self.settled()
        self.assertEqual([self.op(n).id for n in ("stage", "stage/ball", "stage/ball/shape")], ids)
        self.assertEqual((stage.par.w.val, ball.par.tx.val, ball.par.Lift.val, ball.op("torus1") is None), (800, 2.0, 1.5, False))
        # A parameter that the program no longer names goes back to its default, as at every operator.
        self.source(self.SCENE.replace("WIDTH", "800").replace(":tx SHIFT", ""))
        self.sync()
        self.settled()
        self.assertEqual((ball.par.tx.val, ball.par.Lift.val), (0.0, 1.5))

    def test_a_parameter_of_a_component_changed_by_hand_is_kept(self):
        self.scene()
        self.sync()
        self.op("stage/ball").par.tx.val = 7.0
        self.assertEqual(self.plan()["operations"], [])
        self.assertIn("main/stage/@/ball/@", self.ok("sync", "pull")["overrides"]["fields"])
        self.scene("800")
        self.sync()
        self.assertEqual((self.op("stage").par.w.val, self.op("stage/ball").par.tx.val), (800, 7.0))
        self.scene("800", "3.0")
        self.fails(3, "main/stage/@/ball/@", "plan")

    def test_another_class_of_component_needs_another_name(self):
        self.source('(let [a (component :class containerCOMP (td/constantCHOP :id "k"))] (outputs :v a))')
        self.sync()
        self.source('(let [a (component :class geometryCOMP (td/constantCHOP :id "k"))] (outputs :v a))')
        self.assertIn("a new :id", self.fails(3, "class", "send")["next"])
        self.assertEqual(self.op("a").OPType, "containerCOMP")

    def test_components_follow_the_optimization_level(self):
        self.scene()
        self.sync()
        ids = {n: self.op(n).id for n in ("stage", "stage/ball", "stage/ball/shape", "stage/view")}
        for level in ("O0", "O1"):
            self.tdl("--opt-level", level, "plan")
            p = self.ok("--opt-level", level, "plan", "--out", self.change)
            self.assertEqual([o for o in p["operations"] if o["kind"] in ("CreateNode", "DeleteNode")], [])
        self.assertEqual({n: self.op(n).id for n in ids}, ids)

    def test_a_copied_component_is_not_ours(self):
        self.walk()
        self.sync()
        td.duplicate(self.op("leg"), "leg1")
        self.assertEqual(self.plan()["operations"], [])

    def test_layout_sorts_every_network(self):
        self.walk()
        self.sync()
        v = self.ok("layout")
        self.assertEqual(v["not_there"], 0)
        inside = [o for o in self.op("leg")._kids if not o.utility]
        self.assertEqual(len({(o.nodeX, o.nodeY) for o in inside}), len(inside))
        self.ok("layout")
        self.assertEqual(sum(o.utility for o in self.op("leg")._kids), 1)
        self.settled()

    def test_sorting_a_project_of_several_files_changes_nothing_but_places(self):
        self.write_file("src/parts.tdl", """(module parts)
; Hearing.
(defn hear [[s CHOP]] CHOP
  (component
    (let [calm (td/lagCHOP :id "calm" :inputs [s] :lag1 0.5)
          ; Never above one.
          safe (td/mathCHOP :id "safe" :inputs [calm] :gain 0.5)]
      safe)))""")
        self.write_file("src/main.tdl", """(module stage)
(use parts :as p)
(defpatch main []
  (let [; The music.
        a (td/constantCHOP :id "a" :const0value 1.0)
        one (p/hear a) two (p/hear one)]
    (outputs :v two)))""")
        self.sync()
        self.ok("layout")
        titles = lambda n: sorted(o.par.Titletext.val for o in self.op(n)._kids if o.utility)  # noqa: E731
        self.assertEqual([titles("one"), titles("two")], [["Hearing", "Never above one"]] * 2)
        self.assertEqual(sorted(o.par.Titletext.val for o in self.op()._kids if o.utility), ["The music"])

        def network():
            at = os.path.join(self.tmp, "s.json")
            self.ok("snapshot", "--out", at)
            with open(at, encoding="utf-8") as f:
                return [{k: v for k, v in o.items() if k != "position"} for o in json.load(f)["objects"]]

        before, notes = network(), {o.id for o in self.op("one")._kids if o.utility}
        self.op("one/calm").nodeX = 5000
        self.assertEqual(self.ok("layout")["moved"], 1)
        self.assertEqual((network(), {o.id for o in self.op("one")._kids if o.utility}), (before, notes))
        self.settled()

    def test_looking_inside(self):
        self.walk()
        self.sync()
        v = self.ok("observe", "leg/knee", "main/leg/@/own", "--cook")
        self.assertEqual([o["name"] for o in v["operators"]], ["leg/knee", "leg/own"])

    # ---- the first steps of a project

    def test_a_new_project_can_be_sent_at_once(self):
        at = os.path.join(self.tmp, "my first-project")
        self.fails(2, "address that the bridge printed", "new", at)
        self.assertFalse(os.path.exists(at))
        v = self.ok("new", at, self.url)
        self.assertEqual(v["component"], "/project1/my_first_project")
        self.assertIn("tdl.toml", v["written"])
        self.assertNotIn(b"auto_approve", self.bytes_of(at, "tdl.toml"))
        home = os.path.join(at, ".agents", "skills", "tdl")
        ours = [".agents/skills/tdl/SKILL.md"]
        self.assertEqual([w for w in v["written"] if "skills" in w], ours)
        self.assertEqual(os.listdir(home), ["SKILL.md"])
        self.assertEqual(self.bytes_of(at, "AGENTS.md"), self.bytes_of(ROOT, "agents", "AGENTS.md"))
        self.skill_is_ours(home)
        with open(os.path.join(home, "SKILL.md"), "a") as f:
            f.write("old")
        # A file that is no part of the skill, also one of an earlier `tdl`, stays as it is.
        with open(os.path.join(home, "LANGUAGE.md"), "w") as f:
            f.write("earlier")
        self.edit_new = os.path.join(at, "src", "main.tdl")
        with open(self.edit_new, "a") as f:
            f.write("; mine\n")
        # Again: only the skill is brought up to date.
        with open(os.path.join(at, "AGENTS.md"), "a") as f:
            f.write("mine\n")
        rest = {n: self.bytes_of(at, n) for n in ("AGENTS.md", "tdl.toml", ".gitignore", "src/main.tdl")}
        self.assertTrue(rest["src/main.tdl"].endswith(b"; mine\n"))
        self.assertEqual(self.ok("new", at)["written"], ours)
        self.skill_is_ours(home)
        self.assertEqual(self.bytes_of(home, "LANGUAGE.md"), b"earlier")
        self.assertEqual({n: self.bytes_of(at, n) for n in rest}, rest)
        self.dir = at
        self.assertEqual(self.ok("check")["can_be_sent"], True)
        found = self.ok("schema", "find", "NOISE", "top")
        self.assertIn("noiseTOP", found["classes"])
        self.assertNotIn("noiseCHOP", found["classes"])
        self.assertEqual(json.loads(json.dumps(self.ok("build")))["ok"], True)

    @staticmethod
    def bytes_of(*path):
        with open(os.path.join(*path), "rb") as f:
            return f.read()

    def skill_is_ours(self, home):
        self.assertEqual(self.bytes_of(home, "SKILL.md"), self.bytes_of(ROOT, "agents", "skills", "tdl", "SKILL.md"))

    def test_links_to_a_skill_stay(self):
        """The whole directory, or the file."""
        own = os.path.join(self.tmp, "own")
        os.mkdir(own)
        with open(os.path.join(own, "SKILL.md"), "w") as f:
            f.write("mine")
        at = os.path.join(self.tmp, "linked")
        self.ok("new", at, self.url)
        home = os.path.join(at, ".agents", "skills", "tdl")
        os.remove(os.path.join(home, "SKILL.md"))
        os.symlink(os.path.join(own, "SKILL.md"), os.path.join(home, "SKILL.md"))
        self.assertEqual(self.ok("new", at)["written"], [])
        self.assertTrue(os.path.islink(os.path.join(home, "SKILL.md")))
        shutil.rmtree(home)
        os.symlink(own, home)
        self.assertEqual(self.ok("new", at)["written"], [])
        self.assertEqual((os.path.islink(home), os.listdir(own), self.bytes_of(own, "SKILL.md")), (True, ["SKILL.md"], b"mine"))

    def test_send_says_what_happened(self):
        self.source('(let [k (td/constantCHOP :id "k" :const0value 1.0)] (outputs :v k))')
        v = self.ok("send", "--dry-run")
        self.assertEqual((v["sent"], v["changes"]["create"], self.inside()), (False, 1, []))
        v = self.ok("send")
        self.assertEqual((v["sent"], v["outcome"], self.stderr), (True, "confirmed", ""))
        self.assertEqual(self.ok("send")["sent"], False)
        self.op("k").par.const0value.val = 5.0
        self.source('(let [k (td/constantCHOP :id "k" :const0value 2.0)] (outputs :v k))')
        self.assertEqual(self.fails(3, "main/k", "send")["sent"], False)
        self.assertEqual(self.op("k").par.const0value.val, 5.0)


if __name__ == "__main__":
    unittest.main()
