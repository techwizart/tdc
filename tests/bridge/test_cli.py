"""End to end: the real `tdl` program, the real HTTP listener and dispatcher, a stand-in for the TouchDesigner API."""
import json
import os
import shutil
import threading
import time
import types
import unittest

from rig import Rig, fake_td, install, quiet, td


WALK = """  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        leg (component
              (let [own (td/nullCHOP :id "own" :inputs [clock])
                    joint (td/nullCOMP :id "joint" :parentxformsrc "specify" :parentobject (ref base))
                    knee (td/mathCHOP :id "knee" :inputs [own] :gain GAIN)]
                knee))
        out (td/nullCHOP :id "out" :inputs [leg])]
    (outputs :v out))"""


class Plugins(Rig):
    PROGRAM = """  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        beat (td/beatfinderCHOP :id "beat" :inputs [clock] :Method "flux" :Threshold 0.25 :Hold true)
        out (td/nullCHOP :id "out" :inputs [beat])]
    (outputs :v out))"""

    def test_a_plugin_is_learned_and_used_like_any_other_operator(self):
        self.source(self.PROGRAM)
        self.fails(1, "E301", "check")
        v = self.ok("schema", "learn", "--list")
        self.assertEqual([c["class"] for c in v["custom"]], ["beatfinderCHOP"])
        self.assertFalse(os.path.exists(os.path.join(self.dir, "custom-operators.json")))
        v = self.ok("schema", "learn")
        self.assertEqual([c["class"] for c in v["learned"]], ["beatfinderCHOP"])
        self.assertEqual(self.ok("schema", "inspect", "beatfinderCHOP", "Method")["declared"]["menu"]["values"], ["energy", "flux"])
        self.sync()
        self.assertEqual((self.op("beat").par.Method.val, self.op("beat").par.Threshold.val, self.op("beat").par.Hold.val), ("flux", 0.25, True))
        self.settled()
        self.assertEqual(self.op().parent().op("probe"), None)
        self.assertEqual([o.OPType for o in td.op("/tdl_bridge/probe").children], [])

    def test_mistakes_with_a_plugin_are_found_before_sending(self):
        self.source(self.PROGRAM)
        self.ok("schema", "learn", "beatfinderCHOP")
        self.edit_file("src/main.tdl", ":Threshold", ":Treshold")
        self.fails(1, "E302", "check")
        self.edit_file("src/main.tdl", ":Treshold 0.25", ':Threshold "high"')
        self.fails(1, "E210", "check")
        self.fails(1, "cannot create a wrongCHOP", "schema", "learn", "wrongCHOP")


class Components(Rig):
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

    def test_connectors_may_change_their_order(self):
        body = """  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0) c (td/constantCHOP :id "c" :const0value 4.0)
        box (component (let [x (td/nullCHOP :id "x" :inputs [%s]) y (td/nullCHOP :id "y" :inputs [%s])] {:x x :y y}))
        p (td/nullCHOP :id "p" :inputs [(get box :%s)]) q (td/nullCHOP :id "q" :inputs [(get box :%s)])]
    (outputs :p p :q q))"""
        for row in (("a", "b", "x", "y"), ("b", "a", "x", "y"), ("c", "b", "y", "x"), ("b", "c", "y", "y"), ("a", "b", "x", "y")):
            value = dict(a=1.0, b=2.0, c=4.0)
            inner = dict(x=value[row[0]], y=value[row[1]])
            self.source(body % row)
            p = self.plan()
            self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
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
        p = self.plan()
        self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.assertEqual([o.name for o in self.inside()], ["clock"])

    def panel(self, controls, use="speed"):
        self.source('(let [box (component [%s] (let [a (td/constantCHOP :id "a" :const0value %s)] a))] (outputs :v box))' % (controls, use))

    def test_controls_are_made_and_their_positions_belong_to_the_person(self):
        self.panel('speed (slider 0.5 0.0 2.0) steps (slider 3 1 8) glow (toggle true) look (choice "a" ["a" "b"]) note (text "hi") tint (color 1.0 0.4 0.2)')
        self.sync()
        self.settled()
        box = self.op("box")
        self.assertEqual([p.name for p in box.customPars], ["Speed", "Steps", "Glow", "Look", "Note", "Tintr", "Tintg", "Tintb"])
        self.assertEqual([box.par[n].val for n in ("Speed", "Steps", "Glow", "Look", "Note", "Tintg")], [0.5, 3, True, "a", "hi", 0.4])
        self.assertEqual((box.par.Speed.normMin, box.par.Speed.normMax, box.par.Look.menuNames), (0.0, 2.0, ["a", "b"]))
        self.assertEqual(self.op("box/a").par.const0value.expr, "parent().par.Speed")
        # Moving a control is no edit of the program.
        before = self.plan()["base_revision"] if "base_revision" in self.plan() else None
        box.par.Speed.val, box.par.Look.val = 1.5, "b"
        self.settled()
        if before is not None:
            self.assertEqual(self.plan()["base_revision"], before)
        # A new range and start value: what was moved stays, what was not moved follows. One goes, one comes, one changes its kind.
        self.panel('look (choice "c" ["b" "c"]) speed (slider 0.7 0.0 4.0) steps (slider 4 1 9) note (toggle false) size (slider 0.1 0.0 1.0)')
        self.assertEqual([o["kind"] for o in self.sync()], ["SetParam"])
        self.settled()
        self.assertEqual([p.name for p in box.customPars], ["Look", "Speed", "Steps", "Note", "Size"])
        self.assertEqual([box.par[n].val for n in ("Look", "Speed", "Steps", "Note", "Size")], ["b", 1.5, 4, False, 0.1])
        self.assertEqual(box.par.Speed.normMax, 4.0)
        # Without controls the page goes too, and the operators inside stay.
        inner = self.op("box/a").id
        self.source('(let [box (component (let [a (td/constantCHOP :id "a" :const0value 1.0)] a))] (outputs :v box))')
        # Positions that a person chose go only with a yes.
        gone = ["delete:main/box/@#Look", "delete:main/box/@#Speed"]
        self.assertEqual(sorted(self.plan()["approvals_missing"]), gone)
        self.sync(*[x for t in gone for x in ("--approve", t)])
        self.settled()
        self.assertEqual((box.customPars, box.customPages, self.op("box/a").id), ([], [], inner))
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.sync()
        self.settled()
        self.assertEqual(box.par.Speed.val, 0.5)

    def test_a_control_changed_by_hand_shows_and_a_foreign_one_is_kept(self):
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.sync()
        box = self.op("box")
        box.par.Speed.normMax = 9.0
        self.panel("speed (slider 0.5 0.0 3.0)")
        self.assertTrue(self.tdl("plan")[1].get("conflicts"))
        box.par.Speed.normMax = 2.0
        box.appendCustomPage("Mine").appendFloat("Own")
        box.par.Own.val = 7.0
        self.sync()
        self.settled()
        self.assertEqual((box.par.Own.val, box.par.Speed.normMax), (7.0, 3.0))
        self.panel("own (slider 0.5 0.0 1.0)", "own")
        self.assertEqual(self.fails(3, "adopt", "send")["approvals_missing"], ["adopt:main/box/@#Own"])
        self.assertEqual(box.par.Own.val, 7.0)

    def test_an_operator_without_the_wire_it_needs_is_found(self):
        loop = """(let [p (td/constantTOP :id "p") r (rec [[t TOP] (td/feedbackTOP :id "t" %s :top (ref m)) [m TOP] (td/compositeTOP :id "m" :inputs [p t] :operand "add")] m)]
                  (outputs :r r))"""
        self.source(loop % "")
        self.fails(1, "feedbackTOP needs at least 1 wire(s), found 0", "check")
        # Without the list the program looks right, and the host refuses it before anything changes.
        schemas = os.path.join(self.tmp, "schemas")
        shutil.copytree(self.env["TDL_SCHEMAS"], schemas)
        os.remove(os.path.join(schemas, "ports.json"))
        self.env["TDL_SCHEMAS"] = schemas
        self.plan()
        self.fails(1, "needs at least 1 input(s)", *self.apply_args())
        self.assertEqual(self.inside(), [])
        self.source(loop % ":inputs [p]")
        self.sync()
        self.settled()

    def test_numbered_parameters_grow_and_shrink_with_the_program(self):
        body = '(let [k (td/constantCHOP :id "k" %s)] (outputs :v k))'
        row = lambda *v: " ".join(':const%dname "%s" :const%dvalue %s' % (i, n, i, x) for i, (n, x) in enumerate(v))  # noqa: E731
        now = lambda: [(self.op("k").par["const%dname" % i].val, self.op("k").par["const%dvalue" % i].val) for i in range(self.op("k").seq.const.numBlocks)]  # noqa: E731
        self.source(body % row(("a", 1.0), ("b", 2.0), ("c", 3.0)))
        self.sync()
        self.assertEqual(now(), [("a", 1.0), ("b", 2.0), ("c", 3.0)])
        self.settled()
        self.source(body % row(("a", 1.0)))
        self.sync()
        self.assertEqual(now(), [("a", 1.0)])
        self.settled()
        self.source(body % row(("a", 1.0), ("d", 4.0)))
        self.sync()
        self.assertEqual(now(), [("a", 1.0), ("d", 4.0)])
        self.settled()
        # Blocks that a person adds stay.
        self.op("k").seq.const.numBlocks = 3
        self.op("k").par.const2value.val = 9.0
        self.source(body % row(("a", 5.0)))
        self.sync()
        self.assertEqual([x for _, x in now()], [5.0, 0.0, 9.0])
        self.source(body % ":const 2")
        self.assertIn("which is done for you", json.dumps(self.ok("check")))
        self.fails(1, "which is done for you", "send")
        self.source('(component [n (slider 3 1 8) on (toggle true)] (let [k (td/constantCHOP :id "k" :const0value n) s (td/switchCHOP :id "s" :inputs [k k] :index on)] (outputs :v s)))')
        self.ok("check")
        self.source(body % ':const1size 2.0')
        self.fails(1, "E302", "check")

    SHADER = """(module stage)
(extern shade :kind :glsl-pixel :operator :glslTOP :asset "shade.frag" :inputs [TOP] :outputs [TOP] :uniforms {:uSpeed F32 :uSteps F32 :uTint (Vec 3 F32) :uTime F32}
  :alpha :opaque :color-space :linear :resolution :input0 :reason "test")
(defpatch main []
  (component [speed (slider 0.5 0.0 2.0) steps (slider 3 1 8) tint (color 1.0 0.4 0.2)]
    (let [size (td/constantTOP :id "size") clock (td/constantCHOP :id "clock" :const0value 0.5)
          box (component (shade size :id "look" :uSpeed speed :uSteps steps :uTint [(get tint :r) (get tint :g) 0.0] :uTime (channel clock 0)))]
      (outputs :v box))))
"""

    def test_controls_drive_a_shader_directly_and_the_shader_can_go(self):
        with open(os.path.join(self.dir, "shade.frag"), "w") as f:
            f.write("uniform float uSpeed; uniform float uSteps; uniform vec3 uTint; uniform float uTime; out vec4 c;\nvoid main() { c = vec4(uTint * uSpeed * uSteps, uTime); }\n")
        with open(os.path.join(self.dir, "src", "main.tdl"), "w") as f:
            f.write(self.SHADER)
        v = self.ok("send")
        self.assertEqual((v["sent"], v["changes"]["delete"]), (True, 0))
        self.settled()
        look = self.op("box/look")
        self.assertEqual([look.par["vec%dname" % i].val for i in range(look.seq.vec.numBlocks)], ["uSpeed", "uSteps", "uTint", "uTime"])
        self.assertIn("par.Steps", look.par.vec1valuex.expr)
        self.assertIn("par.Speed", look.par.vec0valuex.expr)
        self.assertIn("par.Tintg", look.par.vec2valuey.expr)
        self.assertEqual(look.par.vec2valuez.val, 0.0)
        self.assertEqual(len(look.docked), 2)
        # One uniform less: the others move up, and the parts of a color return to their defaults one by one.
        with open(os.path.join(self.dir, "shade.frag"), "w") as f:
            f.write("uniform float uSpeed; uniform vec3 uTint; uniform float uTime; out vec4 c;\nvoid main() { c = vec4(uTint * uSpeed, uTime); }\n")
        with open(os.path.join(self.dir, "src", "main.tdl"), "w") as f:
            f.write(self.SHADER.replace(" :uSteps F32", "").replace(" :uSteps steps", ""))
        self.ok("send")
        self.assertEqual([look.par["vec%dname" % i].val for i in range(look.seq.vec.numBlocks)], ["uSpeed", "uTint", "uTime"])
        self.settled()
        # The box with the shader goes, together with what TouchDesigner docked there. Nothing is sent before that is approved.
        self.source('(let [size (td/constantTOP :id "size")] (outputs :v size))')
        writes = self.writes()
        v = self.fails(3, "delete:main/box/@/look", "send")
        self.assertEqual((v["sent"], self.writes()), (False, writes))
        self.ok("send", *[x for a in v["approvals_missing"] for x in ("--approve", a)])
        self.assertEqual([o.name for o in self.inside()], ["size"])
        self.settled()

    def test_a_shader_with_too_many_inputs_is_found(self):
        text = """(module stage)
(extern shade :kind :glsl-pixel :operator :glslTOP :asset "shade.frag" :inputs [%s] :outputs [TOP] :uniforms {} :alpha :opaque :color-space :linear
  :resolution :input0 :reason "test")
(defpatch main [] (let [size (td/constantTOP :id "size")] (outputs :v (shade %s :id "look"))))
"""
        with open(os.path.join(self.dir, "shade.frag"), "w") as f:
            f.write("out vec4 c;\nvoid main() { c = vec4(1.0); }\n")
        for n in (4, 3):
            with open(os.path.join(self.dir, "src", "main.tdl"), "w") as f:
                f.write(text % (" ".join(["TOP"] * n), " ".join(["size"] * n)))
            self.fails(1, "glslTOP accepts at most 3 wires, found 4", "check") if n == 4 else self.ok("check")

    def test_verify_names_what_is_wrong_and_what_stands_still(self):
        self.fails(2, "send it first", "verify")
        with open(os.path.join(self.dir, "shade.frag"), "w") as f:
            f.write("uniform float uSpeed; uniform float uSteps; uniform vec3 uTint; uniform float uTime; out vec4 c;\nvoid main() { c = vec4(uTint * uSpeed * uSteps, uTime); }\n")
        with open(os.path.join(self.dir, "src", "main.tdl"), "w") as f:
            f.write(self.SHADER)
        self.ok("send")
        v = self.ok("verify", "box/look")
        self.assertEqual((v["network_is_the_program"], v["errors"], v["warnings"], v["small_images"]), (True, [], [], []))
        self.assertEqual((v["signals"], v["outputs"][0]["moves"]), ({"move": [], "stand_still": ["clock"], "only_zero": []}, False))
        look = self.op("box/look")
        look.warnings = lambda recurse=False: "Warning: the shader has compile errors"
        look.compileResult = "Pixel Shader Compile Results:\nERROR: %s:2: 'nope' : undeclared identifier\n" % self.op("box/look_code").path
        look.width = look.height = 128
        self.op("clock").par.const0value.val = 0.0
        v = self.fails(1, "nope", "verify", "box/look")
        self.assertEqual(v["warnings"][0]["compiler"], ["ERROR: shade.frag:2: 'nope' : undeclared identifier"])
        self.assertEqual((v["small_images"][0]["name"], v["signals"]["only_zero"], v["network_is_the_program"]), ("box/look", ["clock"], True))

    def test_a_new_project_can_be_sent_at_once(self):
        at = os.path.join(self.tmp, "my first-project")
        self.fails(2, "address that the bridge printed", "new", at)
        self.assertFalse(os.path.exists(at))
        v = self.ok("new", at, self.url)
        self.assertEqual(v["component"], "/project1/my_first_project")
        self.assertIn("tdl.toml", v["written"])
        skill = os.path.join(at, ".agents", "skills", "tdl", "SKILL.md")
        with open(skill, "a") as f:
            f.write("old")
        self.edit_new = os.path.join(at, "src", "main.tdl")
        with open(self.edit_new, "a") as f:
            f.write("; mine\n")
        # Again: only the skill is brought up to date.
        self.assertEqual(self.ok("new", at)["written"], [".agents/skills/tdl/SKILL.md"])
        with open(self.edit_new) as f:
            self.assertTrue(f.read().endswith("; mine\n"))
        with open(skill) as f:
            self.assertFalse(f.read().endswith("old"))
        self.dir = at
        self.assertEqual(self.ok("check")["can_be_sent"], True)
        found = self.ok("schema", "find", "NOISE", "top")
        self.assertIn("noiseTOP", found["classes"])
        self.assertNotIn("noiseCHOP", found["classes"])
        self.assertEqual(json.loads(json.dumps(self.ok("build")))["ok"], True)

    def test_the_positions_of_controls_can_be_read(self):
        self.source('(component [speed (slider 0.5 0.0 2.0) look (choice "a" ["a" "b"])] (let [a (td/constantCHOP :id "a" :const0value speed)] (outputs :a a)))')
        self.ok("send")
        self.op().par.Speed.val = 1.5
        v = self.ok("observe", ".")["operators"][0]
        self.assertEqual({k: x["value"] for k, x in v["controls"].items()}, {"Speed": 1.5, "Look": "a"})
        self.source('(component [speed (slider 0.5 0.0 2.0 :page "Sound")] (let [a (td/constantCHOP :id "a" :const0value speed)] (outputs :a a)))')
        self.fails(1, "stands between the controls", "check")

    def test_another_class_needs_another_id(self):
        body = '(let [k (td/constantCHOP :id "k") m (td/%s :id "%s" :inputs [k])] (outputs :m m))'
        self.source(body % ("mathCHOP", "m"))
        self.ok("send")
        self.source(body % ("nullCHOP", "m"))
        self.assertIn("Give main/m a new :id", self.fails(3, "class", "send")["next"])
        self.source(body % ("nullCHOP", "n"))
        self.ok("send", "--approve", "delete:main/m")
        self.assertEqual(sorted(o.name for o in self.inside()), ["k", "n"])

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

    def test_every_kind_of_control(self):
        text = """:page "Sound" gain (slider 1.0 0.0 3.0 :clamp false :help "Loudness") track (file "music.wav") :header "More" where (folder) save (save-file "x.toe")
          source (pick CHOP) image (pick TOPMulti "/a/b") thing (pick OP)
          :page "Look" on (toggle true) now (button) while (hold) place (xyz 0.0 1.0 0.0 :min -5.0 :max 5.0 :enable on :line true) size (wh 1.0 2.0) spot (uv 0.5 0.5)
          a (xy 0.0 0.0) b (xyzw 0.0 0.0 0.0 1.0) c (uvw 0.0 0.0 0.0) d (rgba 1.0 0.0 0.0 1.0) word (combo "free" ["x" "y"]) fixed (text "v1" :locked true :label "Version")"""
        body = """(let [s (td/selectCHOP :id "s" :chops source)
                        a (td/constantCHOP :id "a" :const0value (td-expr F32 :body (* gain (get place :y) while)))
                        f (td/audiofileinCHOP :id "f" :file track :play on)] (outputs :s s :a a :f f))"""
        self.source("(component [%s] %s)" % (text, body))
        self.sync()
        self.settled()
        o = self.op()
        self.assertEqual([p.name for p in o.customPages], ["Sound", "Look"])
        self.assertEqual([p.name for p in o.customPages[0].pars], ["Gain", "Track", "Headermore", "Where", "Save", "Source", "Image", "Thing"])
        self.assertEqual([p.style for p in o.customPages[0].pars], ["Float", "File", "Header", "Folder", "FileSave", "CHOP", "TOPMulti", "OP"])
        self.assertEqual((o.par.Gain.clampMax, o.par.Gain.help, o.par.Track.val, o.par.Image.val, o.par.Headermore.label), (False, "Loudness", "music.wav", "/a/b", "More"))
        self.assertEqual((o.par.Placey.val, o.par.Placex.normMin, o.par.Placex.clampMin, o.par.Placex.enableExpr, o.par.Placex.startSection), (1.0, -5.0, True, "me.par.On", True))
        self.assertEqual((o.par.Sizeh.val, o.par.Sizeh.normMax, o.par.Word.val, o.par.Fixed.readOnly, o.par.Fixed.label), (2.0, 2.0, "free", True, "Version"))
        self.assertEqual(self.op("s").par.chops.expr, "parent().par.Source")
        self.assertEqual(self.op("a").par.const0value.expr, "((parent().par.Gain * parent().par.Placey) * parent().par.While)")
        # Moving to another page keeps the position, and an empty page goes.
        o.par.Gain.val, o.par.Placez.val = 7.5, 3.0
        self.source('(component [:page "Look" place (xyz 0.0 2.0 0.0) :page "All" gain (slider 1.0 0.0 3.0 :clamp false) now (button) ] (let [a (td/constantCHOP :id "a" :const0value gain)] (outputs :a a)))')
        p = self.plan()
        self.sync(*[x for t in p["approvals_missing"] for x in ("--approve", t)])
        self.settled()
        self.assertEqual([(p.name, [x.name for x in p.pars]) for p in o.customPages], [("Look", ["Placex", "Placey", "Placez"]), ("All", ["Gain", "Now"])])
        self.assertEqual((o.par.Gain.val, o.par.Placey.val, o.par.Placez.val, o.par.Placex.enableExpr), (7.5, 2.0, 3.0, ""))
        # Fewer numbers make a new group.
        self.source('(component [place (xy 1.0 2.0) gain (slider 1.0 0.0 3.0 :clamp false)] (let [a (td/constantCHOP :id "a" :const0value gain)] (outputs :a a)))')
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/@#Placez"])
        self.sync("--approve", "delete:main/@#Placez")
        self.settled()
        self.assertEqual(([p.name for p in o.customPars], o.par.Placex.val, o.par.Gain.val), (["Placex", "Placey", "Gain"], 1.0, 7.5))

    def rooted(self, controls, use):
        self.source('(component [%s] (let [a (td/constantCHOP :id "a" :const0value %s) box (component (td/constantCHOP :id "b" :const0value %s))] (outputs :v a :w box)))' % (controls, use, use))

    SCENE = """  (component [size (slider 0.5 0.1 2.0)]
    (let [spin (td/constantCHOP :id "spin")
          stage (component :class containerCOMP :w WIDTH
                  (let [cam (td/cameraCOMP :id "cam" :tz 5.0)
                        ball (component :class geometryCOMP :scale lift :ry (channel spin 0) :tx SHIFT [lift (slider 1.0 0.0 2.0)]
                               (td/sphereSOP :id "shape" :radx size))
                        view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
                    {:view view :ball ball}))
          look (td/nullTOP :id "look" :inputs [(get stage :view)])]
      (outputs :image look)))"""

    def scene(self, width="640", shift="0.0"):
        self.source(self.SCENE.replace("WIDTH", width).replace("SHIFT", shift))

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
        # A parameter that the program no longer names is left alone, as at every operator.
        self.source(self.SCENE.replace("WIDTH", "800").replace(":tx SHIFT", ""))
        self.sync()
        self.settled()
        self.assertEqual(ball.par.tx.val, 2.0)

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

    def test_untouched_contents_from_touchdesigner_go_with_their_component(self):
        self.scene()
        self.sync()
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        p = self.plan()
        self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.settled()
        self.assertEqual([o.name for o in self.inside()], ["spin"])

    def test_changed_contents_from_touchdesigner_are_protected(self):
        self.scene()
        self.sync()
        torus = self.op("stage/ball/torus1")
        mode = type(torus.par.rows.mode)

        def expression():
            torus.par.rows.expr = "me.time.frame"
            torus.par.rows.mode = mode.EXPRESSION

        # Name and class of the torus stay as they were in all of these.
        edits = {
            "a parameter": (lambda: setattr(torus.par.rows, "val", 7), torus.par.rows.reset),
            "a flag": (lambda: setattr(torus, "bypass", True), lambda: setattr(torus, "bypass", False)),
            "an expression": (expression, torus.par.rows.reset),
        }
        for what, (edit, back) in edits.items():
            with self.subTest(what=what):
                self.scene()
                edit()
                self.settled()
                self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
                self.fails(3, "which TouchDesigner made and somebody changed", "send")
                self.assertTrue(torus.valid)
                back()
                self.assertIn("delete:main/stage/@/ball/@", self.plan()["approvals_missing"])

    def test_every_kind_of_edit_inside_is_seen(self):
        """What comes with a component may be a table or have parameters of its own."""
        self.source('(let [deck (component :class containerCOMP (td/constantCHOP :id "k"))] (outputs :v deck))')
        make = fake_td.OP.create

        def create(o, kind, name=None, initialize=True):
            new = make(o, kind, name)
            if kind == "containerCOMP":
                table = make(new, "tableDAT", "rows1")
                table.text = "a\tb"
            return new

        fake_td.OP.create = create
        try:
            self.sync()
        finally:
            fake_td.OP.create = make
        self.settled()
        rows = self.op("deck/rows1")
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        self.assertIn("delete:main/deck/@", self.plan()["approvals_missing"])

        def knob():
            rows.appendCustomPage("Mine").appendFloat("Size")

        edits = {
            "a cell": (lambda: setattr(rows, "text", "a\tc"), lambda: setattr(rows, "text", "a\tb")),
            "a stored value": (lambda: rows.store("k", 1), lambda: rows.unstore("k")),
            "a parameter": (knob, lambda: rows.customPages[0].destroy()),
        }
        for what, (edit, back) in edits.items():
            with self.subTest(what=what):
                edit()
                self.fails(3, "somebody changed", "send")
                self.assertTrue(rows.valid)
                back()
                self.assertIn("delete:main/deck/@", self.plan()["approvals_missing"])

    def test_a_name_that_touchdesigner_takes_is_refused_before_writing(self):
        self.source('(let [g (component :class geometryCOMP (td/torusSOP :id "torus1"))] (outputs :v g))')
        self.plan()
        before = self.writes()
        self.fails(3, "give yours another :id", *self.apply_args())
        self.assertEqual((self.writes(), self.inside()), (before, []))

    def test_a_note_inside_a_component_is_protected(self):
        self.scene()
        self.ok("send")
        note = self.op("stage").create("annotateCOMP", "remember")
        note.utility = True
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        p = self.plan()
        self.plan(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.fails(3, "a note that a person wrote: remember", *self.apply_args())
        self.assertTrue(note.valid)
        note.destroy()
        p = self.plan()
        self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.assertEqual([o.name for o in self.inside() if not o.utility], ["spin"])

    def test_contents_from_touchdesigner_that_others_read_are_protected(self):
        self.scene()
        self.sync()
        other = td.op("/project1").create("soptoCHOP", "mine")
        other.par.sop.val = self.op("stage/ball/torus1").path
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        self.fails(3, "used by /project1/mine", "send")
        self.assertIsNotNone(self.op("stage/ball/torus1"))
        other.destroy()
        self.assertIn("delete:main/stage/@", self.plan()["approvals_missing"])

    def test_contents_changed_after_the_plan_are_protected(self):
        self.scene()
        self.sync()
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        p = self.plan()
        self.plan(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.op("stage/ball/torus1").par.rows.val = 7
        self.fails(3, "E710", *self.apply_args())
        self.assertIsNotNone(self.op("stage/ball/shape"))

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

    DRAWN = """  (let [cam (td/cameraCOMP :id "cam")
          ball (component :class geometryCOMP %s
                 (let [k (td/constantCHOP :id "k" :const0value %s :flags %s) s (td/sphereSOP :id "shape" :flags {%s})] {:k k :s s}))
          view (td/renderTOP :id "view" :camera (ref cam) :geometry (ref ball))]
      (outputs :image view))"""

    def drawn(self, options=":initial :empty", value="1.0", k="{:viewer true}", shape=":render true :display true"):
        self.source(self.DRAWN % (options, value, k, shape))

    def approve_all(self):
        p = self.plan()
        self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        return p

    def test_flags_are_sent_followed_and_given_back(self):
        self.drawn()
        self.sync()
        self.settled()
        ball, shape = self.op("ball"), self.op("ball/shape")
        # Nothing of TouchDesigner is in it, so only the program is drawn.
        self.assertEqual(sorted(o.name for o in ball.children), ["k", "shape"])
        self.assertEqual((shape.render, shape.display, self.op("ball/k").viewer), (True, True, True))
        ids = ball.id, shape.id
        self.drawn(shape=":render true :display false")
        self.assertEqual([(o["kind"], o["field"], o["before"], o["after"]) for o in self.sync()], [("SetParam", "@flag.display", True, False)])
        self.settled()
        self.assertEqual((shape.render, shape.display, (ball.id, shape.id)), (True, False, ids))
        # One that the program no longer names keeps its value and belongs to the person again.
        self.drawn(shape=":render true")
        self.assertIn("is released", json.dumps(self.ok("sync", "pull", "--dry-run")))
        self.settled()
        shape.display = True
        self.settled()
        self.assertTrue(shape.display)

    def test_flags_that_the_program_does_not_name_are_left_alone(self):
        self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
        self.sync()
        k, before = self.op("k"), self.plan()["base_revision"]
        k.viewer = k.display = True
        p = self.plan()
        self.assertEqual((p["operations"], p["base_revision"]), ([], before))
        # A lock that a person set still protects the operator.
        k.lock = True
        self.assertNotEqual(self.plan()["base_revision"], before)
        self.source('(let [n (td/constantCHOP :id "n")] (outputs :v n))')
        self.fails(3, "main/k", "send")
        self.assertTrue(k.valid)

    def test_a_flag_moved_by_hand_is_an_edit(self):
        self.source('(let [k (td/constantCHOP :id "k" :flags {:bypass false})] (outputs :v k))')
        self.sync()
        k = self.op("k")
        k.bypass = True
        self.assertEqual(self.plan()["operations"], [])
        self.assertIn("par.@flag.bypass", json.dumps(self.ok("sync", "pull")["overrides"]))
        self.sync()
        self.assertTrue(k.bypass)
        # One that the program names only now, after a person moved it: the hand wins, visibly, until somebody gives it back.
        self.source('(let [k (td/constantCHOP :id "k" :flags {:bypass false :viewer false})] (outputs :v k))')
        k.viewer = True
        self.assertIn("par.@flag.viewer", self.plan()["overrides"]["fields"]["main/k"])
        self.sync()
        self.assertEqual((k.viewer, k.bypass), (True, True))
        self.ok("sync", "release", "main/k", "flags.viewer")
        self.assertEqual([o["field"] for o in self.sync()], ["@flag.viewer"])
        self.assertEqual((k.viewer, k.bypass), (False, True))
        self.ok("sync", "release", "main/k", "@flag.bypass")
        self.sync()
        self.assertEqual((k.viewer, k.bypass), (False, False))

    def test_a_value_of_a_flag_can_go_into_the_source(self):
        self.source('(let [k (td/constantCHOP :id "k" :flags {:bypass false})] (outputs :v k))')
        self.sync()
        self.op("k").bypass = True
        self.ok("sync", "pull")
        self.sync()
        self.ok("sync", "write-back", "main/k", "flags.bypass")
        with open(os.path.join(self.dir, "src", "main.tdl"), encoding="utf-8") as f:
            self.assertIn("{:bypass true}", f.read())

    def test_locked_operators_take_changes_of_the_program(self):
        body = '(let [k (td/constantCHOP :id "k" :const0value %s :flags {:lock %s}) n (td/nullCHOP :id "n" :inputs [k])] (outputs :v n))'
        self.source(body % ("1.0", "true"))
        self.sync()
        self.settled()
        k = self.op("k")
        self.assertEqual((k.lock, k._value()), (True, 1.0))
        # The data would stay the old one if it were not unlocked for the change.
        self.source(body % ("2.0", "true"))
        self.sync()
        self.settled()
        self.assertEqual((k.lock, k._value()), (True, 2.0))
        self.source(body % ("3.0", "false"))
        self.sync()
        self.settled()
        self.assertEqual((k.lock, k._value()), (False, 3.0))
        self.source(body % ("4.0", "true"))
        self.sync()
        self.assertEqual((k.lock, k._value()), (True, 4.0))

    def test_data_that_a_person_froze_is_never_replaced(self):
        # The program says that it is open, says nothing, or said once that it is locked.
        cases = {"a": (" :flags {:lock false}",) * 2, "b": ("", ""), "c": (" :flags {:lock true}", "")}

        def program(value, when):
            rows = " ".join('%s (td/constantCHOP :id "%s" :const0value %s%s)' % (n, n, value, f[when]) for n, f in cases.items())
            self.source("(let [%s] (outputs :a a :b b :c c))" % rows)

        program("1.0", 0)
        self.sync()
        program("1.0", 1)
        self.settled()
        for n in cases:
            k = self.op(n)
            k.lock = False
            k._pars["const0value"].__dict__["_val"] = 7.0
            k.lock = True
            k._pars["const0value"].__dict__["_val"] = 1.0
        program("2.0", 1)
        p = self.plan()
        for n in cases:
            self.assertIn("%s is locked by hand and keeps its data" % n, json.dumps(p["notes"]))
        self.assertEqual([o["field"] for o in p["operations"]], ["const0value"] * 3)
        self.ok(*self.apply_args())
        for n in cases:
            k = self.op(n)
            self.assertEqual((k.lock, k._value(), k.par.const0value.val), (True, 7.0, 2.0), n)

    def test_a_lock_of_the_program_opens_as_a_visible_step(self):
        body = '(let [a (component :flags {:lock true} (let [k (td/constantCHOP :id "k" :const0value %s :flags {:lock true})] {:k k}))] (outputs :v (get a :k)))'
        self.source(body % "1.0")
        self.sync()
        moved = []
        td.hooks["flag"] = lambda o, name, v: moved.append((o.name, v)) if name == "lock" and o.name in ("a", "k") else None
        self.source(body % "2.0")
        try:
            ops = self.sync()
        finally:
            td.hooks.clear()
        self.assertEqual(sorted((o["id"], o["field"]) for o in ops), [("main/a/@", "@flag.lock"), ("main/a/@/k", "@flag.lock"), ("main/a/@/k", "const0value")])
        # The outer one opens first and closes last.
        self.assertEqual(moved, [("a", False), ("k", False), ("k", True), ("a", True)])
        self.settled()

    def test_a_locked_operator_can_be_renamed(self):
        body = '(let [k (td/constantCHOP :id "%s" :const0value 1.0 :flags {:lock true}) n (td/nullCHOP :id "n" :inputs [k])] (outputs :v n))'
        self.source(body % "k")
        self.sync()
        self.op("k").name = "other"
        self.ok("sync", "pull")
        self.ok("sync", "release", "main/k", "name")
        self.assertEqual(sorted(o["kind"] for o in self.sync()), ["RenameNode", "SetParam"])
        self.settled()
        self.assertTrue(self.op("k").lock)

    def test_all_locks_close_again_when_one_does_not_open(self):
        body = '(let [%s] (outputs :v a))' % " ".join('%s (td/constantCHOP :id "%s" :const0value V :flags {:lock true})' % (n, n) for n in "abc")
        self.source(body.replace("V", "1.0"))
        self.sync()
        self.source(body.replace("V", "2.0"))
        self.plan()

        def stuck(o, name, v):
            if name == "lock" and not v and o.name == "b":
                raise RuntimeError("held")

        td.hooks["flag"] = stuck
        try:
            code, v = self.tdl(*self.apply_args())
        finally:
            td.hooks.clear()
        self.assertNotEqual(code, 0, v)
        self.assertEqual([self.op(n).lock for n in "abc"], [True] * 3)
        self.assertEqual([self.op(n)._value() for n in "abc"], [1.0] * 3)

    def test_a_named_flag_that_stands_right_already_is_watched_and_recorded(self):
        self.source('(let [k (td/constantCHOP :id "k" :const0value 1.0)] (outputs :v k))')
        self.sync()
        k = self.op("k")
        k.lock = True
        self.source('(let [k (td/constantCHOP :id "k" :const0value 1.0 :flags {:lock true :viewer false})] (outputs :v k))')
        self.settled()
        self.sync()
        self.source('(let [k (td/constantCHOP :id "k" :const0value 2.0 :flags {:lock true :viewer false})] (outputs :v k))')
        self.plan()
        k.viewer = True
        n = self.writes()
        self.fails(3, "changed after planning", *self.apply_args())
        self.assertEqual(self.writes(), n)
        k.viewer = False
        # The program says that it is locked, so the program may open it.
        self.assertEqual(sorted(o["field"] for o in self.sync()), ["@flag.lock", "const0value"])
        self.assertEqual((k.lock, k._value()), (True, 2.0))
        self.source('(let [x (td/constantCHOP :id "x")] (outputs :v x))')
        self.approve_all()
        self.assertFalse(k.valid)

    def test_a_locked_operator_is_locked_again_after_a_failure(self):
        body = '(let [k (td/constantCHOP :id "k" :const0value %s :flags {:lock true})] (outputs :v k))'
        self.source(body % "1.0")
        self.sync()
        self.source(body % "2.0")
        self.plan()
        k, seen = self.op("k"), []

        def refuse(par, v):
            seen.append(k.lock)
            raise ValueError("not now")

        td.hooks["normalize"] = refuse
        try:
            self.tdl(*self.apply_args())
        finally:
            td.hooks.clear()
        self.assertEqual((seen, k.lock), ([False], True))

    def test_a_text_inside_a_stopped_and_locked_component_changes(self):
        body = '(let [a (component :flags {:lock true :allow-cooking false} (let [k (td/constantCHOP :id "k" :const0value %s)] {:k k}))] (outputs :v (get a :k)))'
        self.source(body % "1.0")
        self.sync()
        self.settled()
        self.assertEqual((self.op("a").lock, self.op("a").allowCooking), (True, False))
        self.source(body % "2.0")
        self.sync()
        self.settled()
        self.assertEqual((self.op("a").lock, self.op("a").allowCooking, self.op("a/k").par.const0value.val), (True, False, 2.0))

    def test_a_flag_that_this_host_cannot_switch_is_refused_before_writing(self):
        # The program only warns about this family, because the help does not name it.
        self.source('(let [m (td/phongMAT :id "m" :flags {:lock true})] (outputs :v m))')
        self.plan()
        before = self.writes()

        def stuck(o, name, v):
            if name == "lock" and v:
                raise RuntimeError("no such flag")

        td.hooks["flag"] = stuck
        try:
            self.fails(1, "cannot switch the flag lock of a phongMAT", *self.apply_args())
        finally:
            td.hooks.clear()
        self.assertEqual((self.writes(), self.inside()), (before, []))

    def test_a_flag_that_fails_in_the_middle_is_partial_and_can_be_sent_again(self):
        self.source('(let [k (td/constantCHOP :id "k" :flags {:viewer true}) n (td/nullCHOP :id "n" :inputs [k])] (outputs :v n))')
        self.plan()

        def stuck(o, name, v):
            if name == "viewer" and v and o.name == "k":
                raise RuntimeError("not now")

        td.hooks["flag"] = stuck
        try:
            code, v = self.tdl(*self.apply_args())
        finally:
            td.hooks.clear()
        self.assertNotEqual(code, 0, v)
        self.assertEqual(sorted(o.name for o in self.inside()), ["k", "n"])
        self.assertFalse(self.op("k").viewer)

    def test_a_flag_moved_between_plan_and_request_is_noticed(self):
        self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
        self.sync()
        self.source('(let [k (td/constantCHOP :id "k" :flags {:viewer true})] (outputs :v k))')
        self.plan()
        k = self.op("k")
        # It is not part of the revision, because no program named it so far. The planned previous value still protects it.
        k.viewer = True
        n = self.writes()
        self.fails(3, "E710", *self.apply_args())
        self.assertEqual(self.writes(), n)
        k.viewer = False
        self.sync()
        k.viewer = False
        self.plan()
        self.settled()

    def test_flags_survive_a_lost_reply(self):
        self.drawn()
        self.plan()
        _, repair = Trouble.lose_reply(self)
        self.fails(5, "E720", *self.apply_args())
        repair()
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.settled()
        self.assertEqual((self.op("ball/shape").render, self.op("ball/torus1")), (True, None))

    def test_an_existing_component_is_emptied_only_after_a_yes(self):
        self.drawn(options="")
        self.assertIn(":initial :empty", json.dumps(self.ok("check")))
        p = self.plan()
        self.assertEqual(p["approvals_missing"], [])
        self.sync()
        torus = self.op("ball/torus1")
        self.assertIn("it is drawn too", json.dumps(self.plan()["notes"]))
        row = next(x for x in self.ok("verify", "view")["not_in_the_program"] if x["name"] == "ball/torus1")
        self.assertEqual((row["from"], row["drawn"]), ("TouchDesigner", True))
        ids = self.op("ball").id, self.op("ball/shape").id
        self.drawn()
        self.fails(3, "delete:main/ball/@/torus1", "send")
        self.assertTrue(torus.valid)
        self.assertEqual([o["field"] for o in self.approve_all()["operations"]], ["@initial"])
        self.assertFalse(torus.valid)
        self.settled()
        self.assertEqual((self.op("ball").id, self.op("ball/shape").id), ids)
        # Without the option nothing comes back.
        self.drawn(options="")
        self.settled()

    def test_a_changed_or_used_first_shape_is_never_removed(self):
        self.drawn(options="")
        self.sync()
        torus = self.op("ball/torus1")
        self.drawn()
        torus.par.rows.val = 7
        self.fails(3, "somebody changed it", "send")
        torus.par.rows.reset()
        other = td.op("/project1").create("soptoCHOP", "mine")
        other.par.sop.val = torus.path
        self.fails(3, "something uses it", "send")
        other.destroy()
        # An operator of the program refers to it, although the program does not know.
        self.op("view").par.camera.val = "cam"
        self.op("cam").par.lookat.val = "ball/torus1"
        self.fails(3, "something uses it", "send")
        self.op("cam").par.lookat.reset()
        torus.comment = "keep this one"
        self.fails(3, "somebody changed it", "send")
        torus.comment = ""
        # Changed between the plan and the request.
        self.plan("--approve", "delete:main/ball/@/torus1")
        torus.render = False
        self.fails(3, "E710", *self.apply_args())
        self.assertTrue(torus.valid)

    def test_first_contents_that_use_each_other_go_together(self):
        make = fake_td.OP.create

        def create(o, kind, name=None, initialize=True):
            new = make(o, kind, name)
            if kind == "containerCOMP":
                a, b = make(new, "constantCHOP", "in1"), make(new, "nullCHOP", "show1")
                b.inputConnectors[0].connect(a.outputConnectors[0])
            return new

        body = '(let [deck (component :class containerCOMP%s (let [k (td/constantCHOP :id "k")] {:k k}))] (outputs :v (get deck :k)))'
        fake_td.OP.create = create
        try:
            self.source(body % "")
            self.sync()
        finally:
            fake_td.OP.create = make
        self.source(body % " :initial :empty")
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/deck/@/in1", "delete:main/deck/@/show1"])
        self.approve_all()
        self.assertEqual([o.name for o in self.op("deck").children], ["k"])
        self.settled()

    def test_what_a_person_adds_later_stays_in_an_empty_component(self):
        self.drawn()
        self.sync()
        mine = self.op("ball").create("torusSOP", "torus1")
        self.drawn(value="2.0")
        self.sync()
        self.settled()
        self.assertTrue(mine.valid)
        self.assertIn("ball/torus1 is not known to come from TouchDesigner itself", json.dumps(self.plan()["notes"]))

    def test_a_name_of_touchdesigner_is_free_in_an_empty_component(self):
        self.source('(let [g (component :class geometryCOMP :initial :empty (td/boxSOP :id "torus1" :flags {:render true}))] (outputs :v g))')
        self.sync()
        self.settled()
        self.assertEqual(self.op("g/torus1").OPType, "boxSOP")

    def test_an_earlier_bridge_is_named(self):
        self.drawn()
        real = self.runtime._hello

        def earlier(a):
            v = real(a)
            v["capabilities"].pop("flags")
            return v

        calls = self.runtime.listener._server.service.calls
        calls["tdl_hello"] = earlier
        try:
            self.fails(4, "version 2.9", "plan")
            self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
            self.plan()
        finally:
            calls["tdl_hello"] = real

    def test_a_base_from_before_the_flags_is_accepted(self):
        self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
        self.sync()
        self.op("k").viewer = True
        path = next(os.path.join(d, f) for d, _, fs in os.walk(os.path.join(self.dir, ".tdl")) for f in fs if f == "base.json")
        with open(path, encoding="utf-8") as f:
            v = json.load(f)
        text = json.dumps(v)
        self.assertIn('"flags"', text)

        def without(x):
            if isinstance(x, dict):
                return {k: without(y) for k, y in x.items() if k != "flags"}
            return [without(y) for y in x] if isinstance(x, list) else x

        with open(path, "w", encoding="utf-8") as f:
            json.dump(without(v), f)
        self.settled()
        # Nobody knows who switched it, so the program may; the plan shows both values.
        self.source('(let [k (td/constantCHOP :id "k" :flags {:viewer false})] (outputs :v k))')
        self.assertEqual([(o["field"], o["before"], o["after"]) for o in self.sync()], [("@flag.viewer", True, False)])

    STAGE = """  (let [far (td/cameraCOMP :id "far") lamp (td/lightCOMP :id "lamp") where (td/patternCHOP :id "where" :channelname "t[xyz]" :length %s)
          stage (component :class containerCOMP
                  (let [near (td/cameraCOMP :id "near") spot (td/lightCOMP :id "spot")
                        dots (component :class geometryCOMP :initial :empty :instancing true :instancecountmode "oplength" :instanceop (ref where) :instancetx "tx"
                               (td/boxSOP :id "box" :flags {:render true}))
                        view (td/renderTOP :id "view" :camera [%s] :geometry %s :lights [(ref lamp) (ref spot)])]
                    view))
          look (td/nullTOP :id "look" :inputs [stage])]
      (outputs :image look))"""

    def staged(self, cameras="(ref near) (ref far)", geometry="(ref dots)", length="4096"):
        self.source(self.STAGE % (length, cameras, geometry))

    def test_several_operators_in_one_parameter(self):
        self.staged()
        self.sync()
        self.settled()
        view = self.op("stage/view")
        # Each name is written as the operator sees it, also across the border of its component.
        self.assertEqual((view.par.camera.val, view.par.lights.val, view.par.geometry.val), ("near ../far", "../lamp spot", "dots"))
        ids = {n: self.op(n).id for n in ("far", "stage/near", "stage/dots", "stage/dots/box", "stage/view")}
        # Another order is one changed parameter, and nothing is made again. Only the source of the places may remember something.
        self.staged("(ref far) (ref near)", length="5000")
        self.assertEqual(sorted((o["id"], o["field"]) for o in self.sync("--approve", "state:main/where")), [("main/stage/@/view", "camera"), ("main/where", "length")])
        self.settled()
        self.assertEqual((view.par.camera.val, {n: self.op(n).id for n in ids}), ("../far near", ids))
        # Down to one, which is the same as one without brackets, and to a pattern that TouchDesigner reads.
        self.staged("(ref near)", '"do* ^dots9"', "5000")
        self.sync()
        self.settled()
        self.assertEqual((view.par.camera.val, view.par.geometry.val), ("near", "do* ^dots9"))

    def test_a_list_changed_by_hand_is_an_edit(self):
        self.staged()
        self.sync()
        view = self.op("stage/view")
        view.par.camera.val = "../far near"
        self.assertEqual(self.plan()["operations"], [])
        self.assertEqual(self.ok("sync", "pull")["overrides"]["fields"]["main/stage/@/view"]["par.camera"]["value"], {"mode": "references", "targets": ["main/far", "main/stage/@/near"]})
        # Paths from the top mean the same operators, so writing them is no edit.
        self.ok("sync", "release", "main/stage/@/view", "camera")
        self.sync()
        view.par.lights.val = "%s/lamp  spot" % self.op().path
        self.settled()
        self.assertEqual(self.ok("sync", "pull", "--dry-run")["overrides"]["fields"], {})
        # Other parameters of the same operator still change, and the list as it was typed is recognized.
        self.staged(geometry="[(ref dots)]")
        self.source(self.STAGE.replace(":lights [(ref lamp) (ref spot)]", ":lights [(ref lamp) (ref spot)] :resolutionw 640") % ("4096", "(ref near) (ref far)", "(ref dots)"))
        self.assertEqual([o["field"] for o in self.sync()], ["resolutionw"])
        self.settled()
        self.staged()
        # Both sides changed it.
        view.par.camera.val = "../far"
        self.staged("(ref far) (ref near)")
        self.fails(3, "main/stage/@/view#par.camera", "plan")
        self.ok("sync", "resolve", "main/stage/@/view#par.camera", "source")
        self.sync()
        self.assertEqual(view.par.camera.val, "../far near")

    def test_a_list_follows_a_renamed_operator(self):
        for follow in (True, False):
            with self.subTest(touchdesigner_updates_references=follow):
                td.follow_renames = follow
                self.source('(let [a (td/cameraCOMP :id "a") b (td/cameraCOMP :id "b") r (td/renderTOP :id "r" :camera [(ref a) (ref b)])] (outputs :v r))')
                if follow:
                    self.sync()
                self.op("b").name = "eye"
                if not follow:
                    self.op("r").par.camera.val = "a eye"
                self.assertEqual([x["field"] for x in self.plan()["operations"] if x["kind"] == "SetParam"], [])
                self.ok("sync", "pull")
                self.ok("sync", "release", "main/b", "name")
                self.assertEqual([x["kind"] for x in self.sync()], ["RenameNode"])
                self.assertEqual(self.op("r").par.camera.val, "a b")
                self.settled()

    def test_an_operator_in_a_list_of_somebody_else_is_protected(self):
        self.source('(let [a (td/cameraCOMP :id "a") b (td/cameraCOMP :id "b") k (td/constantCHOP :id "k")] (outputs :v k))')
        self.sync()
        other = td.op("/project1").create("renderTOP", "mine")
        other.par.camera.val = "%s/a %s/b" % ((self.op().path,) * 2)
        self.source('(let [a (td/cameraCOMP :id "a") k (td/constantCHOP :id "k")] (outputs :v k))')
        self.fails(3, "/project1/mine", "send")
        # TouchDesigner may also answer with the operators themselves.
        other._pars["camera"].__dict__["_val"] = [self.op("a"), self.op("b")]
        self.fails(3, "/project1/mine", "send")
        # A pattern that leaves it out does not use it.
        other.par.camera.val = "%s/a ^%s/b" % ((self.op().path,) * 2)
        self.approve_all()
        self.assertIsNone(self.op("b"))

    def test_an_earlier_bridge_is_named_for_lists_only(self):
        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_hello"]

        def earlier(a):
            v = real(a)
            v["capabilities"].pop("lists")
            return v

        calls["tdl_hello"] = earlier
        try:
            self.staged()
            self.fails(4, "version 2.10", "plan")
            body = '(let [a (td/cameraCOMP :id "a") b (td/cameraCOMP :id "b") r (td/renderTOP :id "r" :camera [(ref a)] :geometry "geo*" %s)] (outputs :v r))'
            self.source(body % "")
            self.sync()
            # A list that a person made is as unknown to that bridge as one of the program.
            self.op("r").par.camera.val = "a b"
            self.source(body % ":resolutionw 640")
            self.fails(4, "main/r.camera names several operators", "plan")
            self.assertEqual(self.op("r").par.camera.val, "a b")
        finally:
            calls["tdl_hello"] = real

    def test_a_wrong_number_of_instances_never_reaches_touchdesigner(self):
        self.source('(let [g (td/geometryCOMP :id "g" :instancing true :instancecountmode "manual" :numinstances -3)] (outputs :g g))')
        before = self.writes()
        self.fails(1, "at least 0", "send")
        self.assertEqual((self.writes(), self.inside()), (before, []))

    def test_the_project_component_itself_has_controls(self):
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        self.sync()
        root, ids = self.op(), (self.op("a").id, self.op("box/b").id)
        source = td.op("/project1").create("constantCHOP", "outside")
        page = root.appendCustomPage("Mine")
        page.appendFloat("Speed")
        page.appendFloat("Other")
        root.par.Speed.val = 1.25
        self.rooted("speed (slider 0.5 0.0 2.0) glow (toggle true)", "speed")
        self.assertEqual(self.fails(3, "adopt:main/@#Speed", "send")["approvals_missing"], ["adopt:main/@#Speed"])
        self.assertEqual([p.name for p in root.customPars], ["Speed", "Other"])
        self.sync("--approve", "adopt:main/@#Speed")
        self.settled()
        # Nothing is made again, a knob made by hand is taken over with its value, and another one stays.
        self.assertEqual((self.op("a").id, self.op("box/b").id), ids)
        self.assertEqual([root.par[n].val for n in ("Speed", "Glow", "Other")], [1.25, True, 0.0])
        self.assertEqual(self.op("a").par.const0value.expr, "parent().par.Speed")
        self.assertEqual(self.op("box/b").par.const0value.expr, "parent(2).par.Speed")
        root.par.Speed.val = 1.5
        # Looking at another parameter page is no edit either.
        box = self.op("box")
        box._pars["pageindex"] = fake_td.Par(box, "pageindex", {"type": "ParInt", "style": "Int"})
        box.par.pageindex.val = 3
        self.settled()
        self.rooted("size (slider 0.1 0.0 1.0) speed (slider 0.5 0.0 4.0)", "speed")
        self.sync()
        self.settled()
        self.assertEqual(([p.name for p in root.customPars], root.par.Speed.val, root.par.Speed.normMax), (["Other", "Size", "Speed"], 1.5, 4.0))
        self.assertTrue(source.valid)
        self.ok("layout")
        self.settled()
        # A kind that does not fit is refused before anything changes.
        self.rooted("other (toggle true)", "1.0")
        self.fails(3, "made by hand", "plan")
        # Without controls the root is plain again. Removing them needs a yes.
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        p = self.plan()
        self.assertEqual(p["approvals_missing"], ["delete:main/@"])
        self.sync("--approve", "delete:main/@")
        self.settled()
        # What a person made is still there, with the value and the look from before.
        self.assertEqual((sorted(p.name for p in root.customPars), (self.op("a").id, self.op("box/b").id)), (["Other", "Speed"], ids))
        self.assertEqual((root.par.Speed.val, root.par.Speed.page.name, root.par.Speed.normMax), (1.5, "Mine", 1.0))

    def yes(self, *tokens):
        """Sends, after checking that exactly these approvals are asked for and that nothing happened before."""
        writes = self.writes()
        v = self.fails(3, tokens[0], "send")
        self.assertEqual((sorted(v["approvals_missing"]), self.writes()), (sorted(tokens), writes))
        self.ok("send", *[x for t in tokens for x in ("--approve", t)])
        self.settled()

    def test_adoption_and_removal_never_destroy_what_a_person_made(self):
        root = self.sandbox()
        page = root.appendCustomPage("Mine")
        page.appendFloat("Speed", label="My speed")
        page.appendRGB("Tint")
        root.par.Speed.expr = "absTime.seconds"
        root.par.Tintg.val = 0.25
        self.rooted("speed (slider 0.5 0.0 2.0) tint (color 1.0 1.0 1.0)", "speed")
        self.yes("adopt:main/@#Speed", "adopt:main/@#Tintb", "adopt:main/@#Tintg", "adopt:main/@#Tintr")
        self.assertEqual((root.par.Speed.expr, root.par.Speed.label, root.par.Tintg.val), ("absTime.seconds", "Speed", 0.25))
        # One goes from the program, then all.
        self.rooted("tint (color 1.0 1.0 1.0)", "1.0")
        self.ok("send")
        self.assertEqual((root.par.Speed.expr, root.par.Speed.label, root.par.Speed.page.name), ("absTime.seconds", "My speed", "Mine"))
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        self.yes("delete:main/@")
        self.assertEqual((sorted(p.name for p in root.customPars), root.par.Tintg.val), (["Speed", "Tintb", "Tintg", "Tintr"], 0.25))
        self.assertEqual([p.name for p in root.customPages], ["Mine"])

    def test_a_root_from_an_earlier_version_loses_nothing(self):
        self.rooted("speed (slider 0.5 0.0 2.0)", "speed")
        self.ok("send")
        root = self.op()
        # Earlier versions did not note who made a parameter of the root.
        r = root.storage["tdl_bridge"]
        del r["controls"]["adopted"]
        root.par.Speed.val = 1.5
        self.settled()
        self.rooted("size (slider 0.5 0.0 2.0)", "size")
        self.ok("send")
        self.assertEqual((sorted(p.name for p in root.customPars), root.par.Speed.val), (["Size", "Speed"], 1.5))

    def test_a_moved_control_is_removed_only_after_a_yes(self):
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        self.op("box").par.Size.val = 1.0
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.yes("delete:main/box/@#Size")
        self.assertEqual([p.name for p in self.op("box").customPars], ["Speed"])

    def test_a_control_that_others_read_is_protected(self):
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        reader = td.op("/project1").create("mathCHOP", "reader")
        reader.par.gain.expr = "op('tdl_sandbox/box').par.Size * 2"
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.yes("delete:main/box/@#Size")
        self.panel("speed (slider 3 0 8)")
        reader.par.gain.expr = "op('tdl_sandbox/box').par['Speed']"
        self.yes("reset:main/box/@#Speed")

    def test_another_kind_keeps_the_value_where_it_can(self):
        self.panel("speed (slider 0.5 0.0 8.0) name (text \"a\") flow (slider 0.5 0.0 8.0)")
        self.ok("send")
        box = self.op("box")
        box.par.Speed.val, box.par.Name.val, box.par.Flow.expr = 3.0, "b", "me.time.frame"
        self.panel('speed (slider 1 0 8) name (choice "a" ["a" "b"]) flow (slider 2 0 8)')
        self.ok("send")
        self.settled()
        self.assertEqual((box.par.Speed.val, box.par.Speed.style, box.par.Name.val, box.par.Name.style), (3, "Int", "b", "Menu"))
        self.assertEqual((box.par.Flow.expr, box.par.Flow.mode.name), ("me.time.frame", "EXPRESSION"))
        # 3 is no switch position, so this one needs a yes.
        self.panel('speed (toggle true) name (choice "a" ["a" "b"]) flow (slider 2 0 8)', "1.0")
        self.yes("reset:main/box/@#Speed")
        self.assertEqual(box.par.Speed.val, True)

    def test_a_vector_that_shrinks_keeps_the_other_numbers(self):
        self.panel("pos (xyz 1.0 2.0 3.0)", "(get pos :x)")
        self.ok("send")
        box = self.op("box")
        box.par.Posx.val, box.par.Posy.expr = 5.0, "me.time.frame"
        self.panel("pos (xy 1.0 2.0)", "(get pos :x)")
        self.ok("send")
        self.settled()
        self.assertEqual(([p.name for p in box.customPars], box.par.Posx.val, box.par.Posy.expr), (["Posx", "Posy"], 5.0, "me.time.frame"))
        self.panel("pos (xyz 1.0 2.0 3.0)", "(get pos :x)")
        self.ok("send")
        self.assertEqual((box.par.Posx.val, box.par.Posy.expr, box.par.Posz.val), (5.0, "me.time.frame", 3.0))
        box.par.Posz.val = 9.0
        self.panel("pos (xy 1.0 2.0)", "(get pos :x)")
        self.yes("delete:main/box/@#Posz")
        self.assertEqual(box.par.Posx.val, 5.0)

    def test_choices_and_ranges_that_exclude_the_value_need_a_yes(self):
        self.panel('look (choice "a" ["a" "b" "c"]) size (xy 0.0 0.0 :min -9.0 :max 9.0) free (slider 0.5 0.0 9.0 :clamp false)', "1.0")
        self.ok("send")
        box = self.op("box")
        box.par.Look.val, box.par.Sizex.val, box.par.Free.val = "c", 8.0, 8.0
        # Wider or unclamped lists take nothing away.
        self.panel('look (choice "a" ["c" "a" "d"]) size (xy 0.0 0.0 :min -99.0 :max 99.0) free (slider 0.5 0.0 1.0 :clamp false)', "1.0")
        self.ok("send")
        self.settled()
        self.assertEqual((box.par.Look.val, box.par.Sizex.val, box.par.Free.val), ("c", 8.0, 8.0))
        self.panel('look (choice "a" ["a" "b"]) size (xy 0.0 0.0 :min -1.0 :max 1.0) free (slider 0.5 0.0 1.0 :clamp false)', "1.0")
        self.yes("reset:main/box/@#Look", "reset:main/box/@#Sizex")
        self.assertEqual((box.par.Look.val, box.par.Sizex.val, box.par.Free.val), ("a", 0.0, 8.0))

    def test_pages_of_a_person_stay(self):
        self.panel(':page "Sound" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        box = self.op("box")
        box.appendCustomPage("Empty")
        box.appendCustomPage("Look").appendFloat("Mine")
        self.panel(':page "Look" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        self.panel(':page "Empty" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        self.source('(let [box (component (let [a (td/constantCHOP :id "a" :const0value 1.0)] a))] (outputs :v box))')
        self.ok("send")
        self.settled()
        self.assertEqual((sorted(p.name for p in box.customPages), [p.name for p in box.customPars]), (["Empty", "Look"], ["Mine"]))

    def test_an_approval_belongs_to_what_was_seen(self):
        """A person who moves a control between the plan and the write is asked again."""
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.plan()
        self.op("box").par.Size.val = 2.0
        self.fails(3, "delete:main/box/@#Size", *self.apply_args())
        self.assertEqual(self.op("box").par.Size.val, 2.0)

    # ---- channel exports

    def exported(self, name):
        """A CHOP drives the parameter by an export, as TouchDesigner shows it: the parameter only knows who does it."""
        p = self.op("box").par[name]
        by = td.op("/project1").op("driver") or td.op("/project1").create("constantCHOP", "driver")
        p.mode = fake_td.ParMode.EXPORT
        p.__dict__.update(exportOP=by, exportSource=types.SimpleNamespace(index=0))
        return p

    def untouched(self, p, writes):
        """The parameter is the same object with the same export, and nothing was written."""
        self.assertTrue(p.valid and self.op("box").par[p.name] is p)
        self.assertEqual((p.mode, p.exportOP.name, self.writes()), (fake_td.ParMode.EXPORT, "driver", writes))

    def test_an_export_is_never_lost_when_a_control_is_made_again(self):
        xy, xyz, use = "pos (xy 1.0 2.0)", "pos (xyz 1.0 2.0 3.0)", "1.0"
        changes = {
            "contraction": (xyz, xy, "Posx"),
            "expansion": (xy, xyz, "Posy"),
            "four to two": ("pos (xyzw 1.0 2.0 3.0 4.0)", xy, "Posy"),
            "a group to one number": (xyz, "posx (slider 0.5 0.0 1.0)", "Posx"),
            "one number to a group": ("posx (slider 0.5 0.0 1.0)", xy, "Posx"),
            "another style": ("speed (slider 0.5 0.0 8.0)", "speed (slider 1 0 8)", "Speed"),
            "a switch": ("speed (slider 0.5 0.0 8.0)", "speed (toggle true)", "Speed"),
        }
        for what, (old, new, name) in changes.items():
            with self.subTest(what=what):
                self.panel(old, use)
                self.approve_all()
                self.settled()
                p, names = self.exported(name), [x.name for x in self.op("box").customPars]
                self.settled()
                self.panel(new, use)
                n = self.writes()
                for command in ("plan", "send"):
                    v = self.fails(3, "export", command)
                    self.assertIn(name, json.dumps(v))
                # An approval does not help: nobody but the CHOP can give the export back.
                self.fails(3, "export", "send", "--approve", "reset:main/box/@#" + name)
                self.untouched(p, n)
                self.assertEqual([x.name for x in self.op("box").customPars], names)
                self.panel(old, use)
                self.settled()
                # The person takes the export off; then the change goes through.
                p.reset()
                self.panel(new, use)
                self.approve_all()
                self.settled()

    def test_an_export_stays_where_the_parameter_stays(self):
        self.panel("pos (xyz 1.0 2.0 3.0 :min -9.0 :max 9.0) speed (slider 0.5 0.0 2.0)", "1.0")
        self.ok("send")
        ps = [self.exported("Posy"), self.exported("Speed")]
        # Another range, label, page and order, and a control beside it.
        self.panel(':page "Look" speed (slider 0.7 0.0 0.1 :clamp false :label "Pace") pos (xyz 0.0 0.0 0.0 :min 1.0 :max 2.0) more (toggle true)', "1.0")
        self.ok("send")
        self.settled()
        for p in ps:
            self.untouched(p, self.writes())
        self.assertEqual((ps[1].label, ps[1].page.name, self.op("box").par.Posx.val), ("Pace", "Look", 0.0))

    def test_removing_an_exported_parameter_needs_a_yes(self):
        self.panel("pos (xyz 1.0 2.0 3.0) tap (hold)", "1.0")
        self.ok("send")
        box = self.op("box")
        box.par.Posx.val = 5.0
        self.exported("Posz"), self.exported("Tap")
        self.panel("pos (xy 1.0 2.0)", "1.0")
        self.yes("delete:main/box/@#Posz", "delete:main/box/@#Tap")
        self.assertEqual(([p.name for p in box.customPars], box.par.Posx.val), (["Posx", "Posy"], 5.0))

    def test_an_export_that_appears_after_the_plan_stops_the_request(self):
        self.panel("pos (xyz 1.0 2.0 3.0)", "1.0")
        self.ok("send")
        self.panel("pos (xy 1.0 2.0)", "1.0")
        self.plan()
        p, n = self.exported("Posx"), self.writes()
        self.fails(3, "export", *self.apply_args())
        self.untouched(p, n)
        self.assertEqual([x.name for x in self.op("box").customPars], ["Posx", "Posy", "Posz"])
        # The write itself looks again, before it removes the first parameter.
        host = self.runtime.host
        text = json.dumps([{"kind": "xy", "name": "Pos", "label": "Pos", "default": [1.0, 2.0]}])
        with self.assertRaisesRegex(Exception, "export"):
            host._set_controls(self.op("box"), text, "box")
        self.untouched(p, n)
        p.reset()
        self.ok("send")
        self.settled()

    # ---- limits

    def test_a_limit_of_zero_is_a_limit(self):
        wide, wide_int = "(slider 0.5 -9.0 9.0)", "(slider 1 -9 9)"
        pair = "(xy 0.5 0.5 :min -9.0 :max 9.0)"
        rows = [
            # old control, value by hand, new control, whether the value is lost
            (wide, -1.0, "(slider 0.5 0.0 2.0)", True),
            (wide, 1.0, "(slider -0.5 -2.0 0.0)", True),
            (wide, 0.0, "(slider 0.5 0.0 2.0)", False),
            (wide, 0.0, "(slider -0.5 -2.0 0.0)", False),
            (wide, 1.5, "(slider 0.5 0.0 2.0)", False),
            (wide, -1.5, "(slider -0.5 -2.0 0.0)", False),
            (wide_int, -4, "(slider 3 0 8)", True),
            (wide_int, 4, "(slider -3 -8 0)", True),
            (wide_int, 4, "(slider 3 0 8)", False),
            # Limits that are not zero.
            (wide, -3.0, "(slider -0.5 -2.0 -0.25)", True),
            (wide, 0.0, "(slider -0.5 -2.0 -0.25)", True),
            (wide, 0.0, "(slider 0.5 0.25 2.0)", True),
            (wide, -1.0, "(slider -0.5 -2.0 -0.25)", False),
            # Only the look of the slider.
            (wide, -1.0, "(slider 0.5 0.0 2.0 :clamp false)", False),
            (wide, 1.0, "(slider -0.5 -2.0 0.0 :clamp false)", False),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0 :max 2.0)", True),
            (pair, 1.0, "(xy -0.5 -0.5 :min -2.0 :max 0.0)", True),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0)", True),
            (pair, 1.0, "(xy 0.5 0.5 :min 0.0)", False),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0 :max 2.0 :clamp false)", False),
        ]
        for old, value, new, lost in rows:
            with self.subTest(value=value, new=new):
                name = "Sizex" if "xy" in old else "Size"
                self.panel("size " + old, "1.0")
                self.approve_all()
                p = self.op("box").par[name]
                p.val = value
                self.panel("size " + new, "1.0")
                if lost:
                    self.yes("reset:main/box/@#" + name)
                    self.assertEqual(p.val, p.default)
                else:
                    self.ok("send")
                    self.settled()
                    self.assertEqual(p.val, value)
                self.assertTrue(p.valid)

    def test_a_value_below_a_limit_of_zero_after_the_plan_stops_the_request(self):
        self.panel("size (slider 0.5 -9.0 9.0)", "1.0")
        self.ok("send")
        self.panel("size (slider 0.5 0.0 9.0)", "1.0")
        self.plan()
        p = self.op("box").par.Size
        p.val, n = -1.0, self.writes()
        self.fails(3, "reset:main/box/@#Size", *self.apply_args())
        self.assertEqual((p.val, p.normMin, self.writes()), (-1.0, -9.0, n))

    # ---- who made what is in a new component

    EMPTY = '(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))'

    def again(self, path):
        """Somebody deletes an operator and makes one that is equal in everything."""
        o = self.op(path)
        up, kind, name, flags = o.parent(), o.OPType, o.name, dict(o._flags)
        state = self.runtime.host._state(o)
        o.destroy()
        new = up.create(kind, name)
        new._flags.update(flags)
        self.assertEqual(self.runtime.host._state(new), state)
        return new

    def test_an_equal_operator_that_a_person_made_is_theirs(self):
        self.scene()
        self.sync()
        mine, n = self.again("stage/ball/torus1"), self.writes()
        self.settled()
        self.assertNotEqual(self.ok("verify", "look")["not_in_the_program"][0]["from"], "TouchDesigner")
        self.source(self.EMPTY)
        self.fails(3, "ball", "send")
        self.assertTrue(mine.valid and self.writes() == n)
        # With another value as well.
        mine.par.rows.val = 7
        self.fails(3, "ball", "send")
        self.assertTrue(mine.valid)
        self.scene()
        self.settled()
        mine.destroy()
        self.source(self.EMPTY)
        self.approve_all()
        self.settled()

    def test_an_equal_operator_of_a_person_stays_when_a_component_is_emptied(self):
        self.drawn(options="")
        self.sync()
        mine = self.again("ball/torus1")
        self.drawn()
        self.assertEqual(self.plan()["approvals_missing"], [])
        self.sync()
        self.assertTrue(mine.valid)
        self.settled()

    def test_an_equal_operator_deeper_inside_counts_too(self):
        make = fake_td.OP.create

        def create(o, kind, name=None, initialize=True):
            new = make(o, kind, name)
            if kind == "containerCOMP":
                make(make(new, "baseCOMP", "tools"), "constantCHOP", "one")
            return new

        fake_td.OP.create = create
        try:
            self.source('(let [deck (component :class containerCOMP (let [k (td/constantCHOP :id "k")] {:k k}))] (outputs :v (get deck :k)))')
            self.sync()
        finally:
            fake_td.OP.create = make
        self.source(self.EMPTY)
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/deck/@", "delete:main/deck/@/k"])
        mine = self.again("deck/tools/one")
        self.fails(3, "which TouchDesigner made and somebody changed", "send")
        self.assertTrue(mine.valid)

    def test_an_operator_made_again_after_the_plan_stops_the_request(self):
        self.scene()
        self.sync()
        self.source(self.EMPTY)
        p = self.plan()
        self.plan(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        mine, n = self.again("stage/ball/torus1"), self.writes()
        self.fails(3, "E710", *self.apply_args())
        self.assertTrue(mine.valid and self.op("stage/ball/shape") is not None and self.writes() == n)

    def test_after_opening_the_project_nobody_can_tell_who_made_it(self):
        self.scene()
        self.sync()
        td.reopen()
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.settled()
        torus, n = self.op("stage/ball/torus1"), self.writes()
        self.source(self.EMPTY)
        self.fails(3, "opened again", "send")
        self.assertTrue(torus.valid and self.writes() == n)
        # A visible change is still called one.
        torus.par.rows.val = 7
        self.fails(3, "somebody changed", "send")
        # The person removes it, and the way is free.
        torus.destroy()
        self.approve_all()
        self.settled()
        self.assertEqual([o.name for o in self.inside()], ["spin"])

    def test_after_opening_the_project_a_component_is_not_emptied(self):
        self.drawn(options="")
        self.sync()
        td.reopen()
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.drawn()
        self.fails(3, "opened again", "send")
        self.op("ball/torus1").destroy()
        self.ok("send")
        self.settled()

    def test_a_record_of_an_earlier_bridge_proves_nothing(self):
        self.scene()
        self.sync()
        self.op("stage/ball").storage["tdl_bridge"].pop("who", None)
        self.source(self.EMPTY)
        self.fails(3, "opened again", "send")
        self.assertIsNotNone(self.op("stage/ball/torus1"))

    def test_a_restarted_bridge_still_knows_what_touchdesigner_made(self):
        self.scene()
        self.sync()
        quiet(install.restart)
        self.source(self.EMPTY)
        self.approve_all()
        self.settled()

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

    def test_looking_inside(self):
        self.walk()
        self.sync()
        v = self.ok("observe", "leg/knee", "main/leg/@/own", "--cook")
        self.assertEqual([o["name"] for o in v["operators"]], ["leg/knee", "leg/own"])


class Everyday(Rig):
    def test_doctor_create_update_and_empty_replan(self):
        d = self.ok("doctor", env={"TDL_BRIDGE_TOKEN": "unrelated-secret-in-the-environment"})
        self.assertEqual((d["ready_to_write"], d["authentication"], d["live_conformance"]), (True, "none", "modeled"))
        self.assertEqual([o["kind"] for o in self.sync()], ["CreateNode"] * 3)
        self.assertEqual(self.op("result1")._value(), 0.5)
        self.settled()
        before = [self.op(n).id for n in ("source1", "scale1", "result1")]
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        ops = self.sync()
        self.assertEqual([(o["kind"], o["id"], o["field"], o["before"], o["after"]) for o in ops], [("SetParam", "main/scale1", "gain", 2, 3)])
        self.assertEqual(self.op("result1")._value(), 0.75)
        self.assertEqual(before, [self.op(n).id for n in ("source1", "scale1", "result1")])
        self.settled()

    def test_the_host_and_the_program_compute_the_same_revision(self):
        self.sync()
        self.op("scale1").par.postoff.val = 1e-7
        self.op("scale1").par.preop.val = "square"
        other = self.op().create("textDAT", "notes")
        other.text = 'Grüße "\\\n\t\x01 \U00010000 '
        path = os.path.join(self.tmp, "live.json")
        v = self.ok("snapshot", "--out", path)
        host = self.runtime.host
        scope = next(iter(self.runtime.scopes.values()))
        import tdl_bridge_live as live

        self.assertEqual(live.snapshot.build(host, scope, self.runtime.settings.limits).revision, v["revision"])
        with open(path, encoding="utf-8") as f:
            s = json.load(f)
        notes = next(o for o in s["objects"] if o["name"] == "notes")
        self.assertEqual((notes["content"], notes["owner"], notes["logical_id"]), (other.text, None, None))

    def test_a_value_equal_to_the_default_stays_explicit(self):
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 1.0")
        self.sync()
        self.settled()

    def test_single_precision_storage_is_not_a_change(self):
        fake_td.SINGLE.add(("mathCHOP", "gain"))
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 0.035")
        self.sync()
        self.assertNotEqual(self.op("scale1").par.gain.val, 0.035)
        self.settled()
        self.op("scale1").par.gain.val = 0.036
        self.assertEqual(self.plan()["operations"], [])
        self.assertAlmostEqual(self.ok("sync", "pull")["overrides"]["fields"]["main/scale1"]["par.gain"]["value"]["value"], 0.036, 6)

    def test_replay_returns_the_receipt_and_a_reused_id_is_refused(self):
        self.plan()
        args = self.apply_args("--request-id", "one")
        self.ok(*args)
        n = self.writes()
        self.assertTrue(self.ok(*args)["receipt"]["replayed"])
        # A second machine without a local journal reaches the host, which answers from its own.
        call = json.loads(self.runtime.journal._db.execute("SELECT receipt FROM requests").fetchone()[0])
        with open(self.change, encoding="utf-8") as f:
            c = json.load(f)
        a = {k: c["plan"][k] for k in ("session", "project", "root", "target", "base_revision")}
        a.update(protocol="tdl.host/1", request_id="one", plan_hash=c["plan_hash"], plan=c["plan"])
        self.assertEqual(self.runtime.applier.run(a), call)
        a["plan_hash"] = "0" * 64
        self.assertEqual(self.runtime.applier.run(a)["code"], "E711")
        self.assertEqual(self.writes(), n)

    def test_conflict_pull_override_and_write_back(self):
        self.sync()
        self.op("scale1").par.gain.val = 2.5
        self.op("scale1").nodeX = 777
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        n = self.writes()
        self.fails(3, "main/scale1#par.gain", "plan", "--out", self.change)
        self.assertEqual((self.op("scale1").par.gain.val, self.writes()), (2.5, n))
        self.ok("sync", "resolve", "main/scale1#par.gain", "live")
        self.plan()
        self.ok(*self.apply_args())
        self.assertEqual(self.op("scale1").par.gain.val, 2.5)
        self.ok("sync", "release", "main/scale1", "gain")
        self.sync()
        self.assertEqual((self.op("scale1").par.gain.val, self.op("scale1").nodeX), (3.0, 777))
        self.op("scale1").par.gain.val = 4.5
        self.ok("sync", "pull")
        self.settled()
        self.ok("sync", "write-back", "main/scale1", "gain")
        with open(os.path.join(self.dir, "src/main.tdl"), encoding="utf-8") as f:
            self.assertIn(":gain 4.5", f.read())
        self.settled()

    def test_structure_branch_rename_rewire_and_delete(self):
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [a b] :chopop "add") out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out))''')
        self.sync()
        mine = self.op().create("noiseCHOP", "mine")
        self.op("m").nodeX, keep = -50, {n: self.op(n).id for n in ("a", "b", "m", "out", "mine")}
        # A gap in slot 0, a second consumer of `b`, a new branch.
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [(none) b a] :chopop "add") lagged (td/lagCHOP :id "lagged" :inputs [b] :lag1 0.2)
        out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out :w lagged))''')
        kinds = [o["kind"] for o in self.sync()]
        self.assertEqual(sorted(set(kinds)), ["CreateNode", "SetInput"])
        self.assertEqual([None if w is None else w[0].name for w in self.op("m")._wires], [None, "b", "a"])
        self.assertEqual({n: self.op(n).id for n in keep}, keep)
        self.assertEqual((self.op("m").nodeX, mine.valid), (-50, True))
        self.settled()
        # A leaf goes only with an approval.
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [(none) b a] :chopop "add") out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out))''')
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/lagged"])
        self.fails(3, "delete:main/lagged", *self.apply_args())
        self.sync("--approve", "delete:main/lagged")
        self.assertIsNone(self.op("lagged"))
        self.settled()

    def test_deleting_something_that_others_use_is_refused(self):
        self.sync()
        user = td.op("/project1").create("selectCHOP", "elsewhere")
        user.par.chops.val = "tdl_sandbox/result1"
        self.source('  (let [src (td/constantCHOP :id "source1" :const0value 0.25) scaled (td/mathCHOP :id "scale1" :inputs [src] :gain 2.0)] (outputs :v scaled))')
        self.fails(3, "/project1/elsewhere", "plan", "--approve", "delete:main/result1")
        user.par.chops.val = ""
        user.par.chops.expr = "op('tdl_sandbox').op('x') or parent().op('result1')"
        self.fails(3, "/project1/elsewhere", "plan", "--approve", "delete:main/result1")
        self.assertIsNotNone(self.op("result1"))

    def test_an_instance_source_may_come_from_any_family(self):
        body = '(let [a (td/noiseCHOP :id "a") b (td/tableDAT :id "b") c (td/noiseTOP :id "c") g (td/geometryCOMP :id "g" :instanceop (ref %s) :instancecolorop (ref c))] (outputs :g g))'
        self.source(body % "a")
        self.sync()
        self.settled()
        g = self.op("g")
        self.assertEqual((g.par.instanceop.val, g.par.instancecolorop.val), ("a", "c"))
        self.source(body % "b")
        # An object of a scene keeps nothing, so the change needs no yes.
        self.assertEqual(self.plan()["approvals_missing"], [])
        self.assertEqual([(o["kind"], o.get("field")) for o in self.sync()], [("SetParam", "instanceop")])
        self.settled()
        self.assertEqual((self.op("g") is g, g.par.instanceop.val), (True, "b"))

    def test_references_to_a_renamed_operator_follow(self):
        body = '''  (let [cam (td/cameraCOMP :id "%s" :tz 5.0) r (td/renderTOP :id "r" :camera (ref cam))] (outputs :v r))'''
        for follow in (True, False):
            with self.subTest(touchdesigner_updates_references=follow):
                td.follow_renames = follow
                self.source(body % "cam")
                if follow:
                    self.sync()
                cam = self.op("cam").id
                self.op("cam").name = "eye"
                if not follow:
                    self.op("r").par.camera.val = "eye"
                self.assertEqual([x["field"] for x in self.plan()["operations"] if x["kind"] == "SetParam"], [])
                self.ok("sync", "pull")
                self.ok("sync", "release", "main/cam", "name")
                self.assertEqual([x["kind"] for x in self.sync()], ["RenameNode"])
                self.assertEqual((self.op("cam").id, self.op("r").par.camera.val), (cam, "cam"))
                self.settled()

    def test_observation_is_bounded(self):
        self.sync()
        v = self.ok("observe", "main/result1", "--samples", "4")["operators"][0]
        self.assertEqual((v["name"], v["channels"][0]["values"], v["cook"]["forced"]), ("result1", [0.5], False))
        self.assertEqual(self.op("result1").totalCooks, 0)
        self.assertTrue(self.ok("observe", "result1", "--cook")["operators"][0]["cook"]["forced"])
        self.fails(2, "no operator", "observe", "elsewhere")
        image = self.op().create("constantTOP", "picture")
        jpg = os.path.join(self.tmp, "p.jpg")
        self.ok("observe", "picture", "--preview", jpg)
        self.assertEqual(os.path.getsize(jpg), 8)
        image.__dict__["width"] = 40000
        self.assertIn("larger than", json.dumps(self.ok("observe", "picture", "--preview", jpg)))


class Visual(Rig):
    example = "audio-visual"

    def test_a_channel_drives_an_image(self):
        self.sync()
        glow = td.op("/project1/tdl_visual/glow")
        self.assertEqual((glow.par.brightness1.expr, glow.par.brightness1.mode.name), ("op('smooth')[0]", "EXPRESSION"))
        self.assertEqual(self.plan()["operations"], [])
        # Expressions that a person writes are read and kept as text.
        glow.par.brightness1.expr = "__import__('os').system('x')"
        v = self.ok("sync", "pull", "--dry-run")
        self.assertIn("__import__", json.dumps(v))


class Open(Rig):
    """No list of permitted operators, no policy, no prepared component."""

    def test_the_component_is_created_with_everything_above_it(self):
        self.edit_file("tdl.toml", 'root = "/project1/tdl_sandbox"', 'root = "/show/scenes/main"')
        d = self.ok("doctor")
        self.assertIn("will be created", json.dumps(d))
        self.assertIsNone(td.op("/show"))
        self.sync()
        self.assertEqual(sorted(o.name for o in td.op("/show/scenes/main").children), ["result1", "scale1", "source1"])
        self.settled()
        self.ok("doctor")

    def test_any_operator_and_expression_is_accepted(self):
        self.source('''  (let [mic (td/audiodeviceinCHOP :id "mic") net (td/oscinCHOP :id "net" :port 7000)
        movie (td/moviefileinTOP :id "movie" :file "C:/clips/a.mov")
        level (td/levelTOP :id "level" :inputs [movie] :brightness1 (py-expr F32 :source (asset "bright.pyexpr") :reason "free form"))]
    (outputs :a mic :b net :c level))''')
        with open(os.path.join(self.dir, "bright.pyexpr"), "w", encoding="utf-8") as f:
            f.write("absTime.seconds % 1")
        self.sync()
        self.assertEqual(self.op("movie").par.file.val, "C:/clips/a.mov")
        self.assertEqual(self.op("level").par.brightness1.expr, "absTime.seconds % 1")
        self.settled()

    def test_everything_deleted_by_hand_is_sent_again(self):
        self.sync()
        for o in self.inside():
            o.destroy()
        self.assertIn("nothing of the earlier network is left", json.dumps(self.plan()["notes"]))
        self.assertEqual([o["kind"] for o in self.sync()], ["CreateNode"] * 3)
        self.settled()
        # Also with the component itself, and after the project was opened again without saving.
        self.op().destroy()
        self.sync()
        td.reopen()
        self.op().destroy()
        self.ok("doctor")
        self.sync()
        self.settled()
        # One missing operator is a decision, not an accident.
        self.op("result1").destroy()
        self.fails(3, "main/result1 was deleted by hand", "sync", "pull")
        self.assertIsNone(self.op("result1"))

    def test_joints_and_merges_can_be_taken_apart(self):
        full = '''  (let [%s all (td/mergeCHOP :id "all" :inputs [%s]) base (td/nullCOMP :id "base") arm (td/nullCOMP :id "arm" :parentobject (ref base))]
    (outputs :v all :w arm))'''
        n = lambda k: (" ".join('c%d (td/constantCHOP :id "c%d")' % (i, i) for i in k), " ".join("c%d" % i for i in k))  # noqa: E731
        self.source(full % n(range(14)))
        self.sync()
        self.settled()
        self.source('  (let [%s all (td/mergeCHOP :id "all" :inputs [%s])] (outputs :v all))' % n((9, 3)))
        need = self.plan()["approvals_missing"]
        self.assertIn("delete:main/arm", need)
        self.sync(*[x for a in need for x in ("--approve", a)])
        self.assertEqual([w[0].name for w in self.op("all")._wires], ["c9", "c3"])
        self.assertEqual(sorted(o.name for o in self.inside()), ["all", "c3", "c9"])
        self.settled()

    def test_sorting_and_notes(self):
        with open(os.path.join(self.dir, "src", "main.tdl"), "w", encoding="utf-8") as f:
            f.write('''(module stage)
; A chain. Each instance is alike.
(define-syntax chain
  (syntax-rules ()
    ((_ v) (let [%s] n7))))
(defpatch main []
  (let [; Sources. Two of them.
        a (td/constantCHOP :id "a") b (td/constantCHOP :id "b")

        ; Work.
        x (chain a)
        y (chain b)
        all (td/mergeCHOP :id "all" :inputs [x y])]
    (outputs :v all)))''' % " ".join('n%d (td/nullCHOP :id "n%d" :inputs [%s])' % (i, i, "n%d" % (i - 1) if i else "v") for i in range(8)))
        self.sync()
        mine = self.op().create("noiseCHOP", "mine")
        self.op("a").nodeX, mine.nodeX = 5000, 77
        v = self.ok("layout")
        self.assertEqual((v["moved"], v["notes"]), (1, 4))
        notes = {o.par.Titletext.val: o for o in self.op()._kids if o.utility}
        self.assertEqual(sorted(notes), ["Sources", "Work", "x: A chain", "y: A chain"])
        self.assertEqual(notes["x: A chain"].par.Bodytext.val, "Each instance is alike.")
        # Every operator lies in exactly one box, boxes do not touch, and signals run to the right.
        box = {t: (o.nodeX, o.nodeY, o.nodeX + o.nodeWidth, o.nodeY + o.nodeHeight) for t, o in notes.items()}
        for o in self.inside():
            home = [t for t, (l, b, r, u) in box.items() if l <= o.nodeX and o.nodeX + 130 <= r and b <= o.nodeY and o.nodeY + 90 <= u]
            self.assertEqual(len(home), 0 if o is mine else 1, (o.name, home))
        rows = list(box.values())
        for i, p in enumerate(rows):
            for q in rows[:i]:
                self.assertTrue(p[2] <= q[0] or q[2] <= p[0] or p[3] <= q[1] or q[3] <= p[1])
        self.assertLess(self.op("a").nodeX, self.op("x_n0").nodeX)
        self.assertLess(self.op("x_n0").nodeX, self.op("x_n7").nodeX)
        self.assertEqual(mine.nodeX, 77)
        # Notes are no part of the graph, stay single, and go with their paragraph.
        self.settled()
        ids = {o.id for o in notes.values()}
        self.assertEqual(self.ok("layout")["moved"], 0)
        self.assertEqual({o.id for o in self.op()._kids if o.utility}, ids)
        self.edit_file("src/main.tdl", "        ; Work.\n", "")
        self.edit_file("src/main.tdl", '(td/constantCHOP :id "b")\n\n', '(td/constantCHOP :id "b")\n')
        self.assertEqual(self.ok("layout")["notes"], 3)

    def test_work_inside_a_component_is_still_protected(self):
        self.source('  (let [b (td/nullCOMP :id "b") k (td/constantCHOP :id "k")] (outputs :v b :w k))')
        self.sync()
        self.op("b").create("noiseCHOP", "mine")
        self.source('  (let [k (td/constantCHOP :id "k")] (outputs :w k))')
        self.fails(3, "E731", "plan", "--approve", "delete:main/b")
        self.assertIsNotNone(self.op("b"))

    def test_another_build_or_catalog_is_still_reported(self):
        self.fails(4, "E401", "--catalog", "2025.33550-macos-arm64", "plan")
        td.app.build = "2025.99999"
        self.addCleanup(setattr, td.app, "build", "2025.33550")
        self.fails(4, "E401", "doctor")

    def test_writes_can_be_switched_off_in_the_project(self):
        self.edit_file("tdl.toml", "mutations = true", "mutations = false")
        self.plan()
        self.fails(2, "E703", *self.apply_args())
        self.assertEqual((self.op(), self.writes()), (None, 0))


class Trouble(Rig):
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

    def test_lost_reply_is_recovered_without_a_second_write(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        _, repair = self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        n = self.writes()
        self.fails(5, "E720", *self.apply_args())
        repair()
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.assertEqual(self.writes(), n)
        self.settled()

    def test_recovery_rejects_a_replaced_neighbor(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        old = self.op("source1")
        wires, store, tags = self.op("scale1"), dict(old.storage), old.tags
        old.destroy()
        new = self.op().create("constantCHOP", "source1")
        new.par.const0value.val, new.storage, new.tags = 0.25, store, tags
        wires.inputConnectors[0].connect(new.outputConnectors[0])
        self.fails(5, "main/source1", "recover")
        # The copied mark does not make the new object ours.
        path = os.path.join(self.tmp, "live.json")
        self.ok("snapshot", "--out", path)
        with open(path, encoding="utf-8") as f:
            row = next(o for o in json.load(f)["objects"] if o["name"] == "source1")
        self.assertEqual((row["owner"], row["logical_id"], row["opaque"]), (None, None, {"claim": "copied"}))

    def test_recovery_rejects_a_replaced_new_operator(self):
        self.plan()

        def swap():
            old = self.op("result1")
            store, tags, wires = dict(old.storage), old.tags, list(old._wires)
            old.destroy()
            new = self.op().create("nullCHOP", "result1")
            store["tdl_bridge"] = dict(store["tdl_bridge"], op=new.id)
            new.storage, new.tags, new._wires = store, tags, wires

        self.lose_reply(lambda: self.runtime.dispatcher.submit(swap, 5))
        self.fails(5, "E720", *self.apply_args())
        self.fails(5, "main/result1 is not the object that the host created", "recover")
        self.assertFalse(os.path.exists(os.path.join(self.dir, ".tdl/sessions/stage/base.json")))

    def test_a_lost_request_can_never_run_later(self):
        self.plan()
        service = self.runtime.listener._server.service
        real, kept = service.calls["tdl_apply"], []
        service.calls["tdl_apply"] = lambda a: kept.append(a) or (_ for _ in ()).throw(ConnectionError("lost"))
        self.fails(5, "E720", *self.apply_args())
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "not_applied")
        self.assertEqual(self.runtime.applier.run(kept[0])["code"], "E710")
        self.assertEqual(self.inside(), [])
        service.calls["tdl_apply"] = real
        self.sync()

    def test_touchdesigner_that_does_not_answer(self):
        self.plan()
        self.runtime.settings.limits["request_ms"] = 300
        # Not responding at all: nothing is sent, nothing is recorded.
        self.fails(2, "E701", *self.apply_args(), frames=False)
        # Freezing after the checks of the client: the write waits, expires and never runs.
        d, service = self.runtime.dispatcher, self.runtime.listener._server.service
        real = service.calls["tdl_apply"]

        def freeze(a):
            d.pump = lambda *_: 0
            return real(a)

        service.calls["tdl_apply"] = freeze
        self.fails(5, "E720", *self.apply_args())
        service.calls["tdl_apply"] = real
        del d.pump
        for _ in range(20):
            td.frame()
        self.assertEqual(self.inside(), [])
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "not_applied")
        self.assertIn("did not take the request", json.dumps(self.fails(2, "E701", "doctor", frames=False)))

    def test_failure_in_the_middle_is_partial_and_keeps_the_base(self):
        self.sync()
        base = os.path.join(self.dir, ".tdl/sessions/stage/base.json")
        with open(base, encoding="utf-8") as f:
            before = f.read()
        self.edit_file("src/main.tdl", ":const0value 0.25", ":const0value 0.5")
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        td.hooks["normalize"] = lambda p, v: 9.0 if p.name == "gain" else v
        v = self.fails(5, "E721", *self.apply_args())
        self.assertIn("reads back", json.dumps(v))
        td.hooks.clear()
        with open(base, encoding="utf-8") as f:
            self.assertEqual(f.read(), before)
        r = json.loads(self.runtime.journal._db.execute("SELECT receipt FROM requests ORDER BY created DESC").fetchone()[0])
        self.assertEqual([(x["index"], x["ok"]) for x in r["results"]], [(0, False)] if r["results"][0]["ok"] is False else [(0, True), (1, False)])

    def test_manual_edit_between_plan_and_apply(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        n = self.writes()
        self.op("source1").par.const0value.val = 0.9
        self.fails(3, "E710", *self.apply_args())
        self.assertEqual((self.op("scale1").par.gain.val, self.writes()), (2.0, n))

    def test_a_copy_with_our_marks_is_not_ours(self):
        self.sync()
        copy = td.duplicate(self.op("scale1"), "scale2")
        self.settled()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.sync()
        self.assertEqual((self.op("scale1").par.gain.val, copy.par.gain.val), (3.0, 2.0))

    def test_two_clients_at_once(self):
        self.plan()
        a, b = self.start(*self.apply_args("--request-id", "a")), None
        other = os.path.join(self.tmp, "second")
        import shutil

        shutil.copytree(self.dir, other, ignore=shutil.ignore_patterns(".tdl"))
        first, self.dir = self.dir, other
        b = self.start(*self.apply_args("--request-id", "b"))
        done = {}
        threads = [threading.Thread(target=lambda k=k, p=p: done.__setitem__(k, (p.communicate(), p.returncode))) for k, p in (("a", a), ("b", b))]
        [t.start() for t in threads]
        while any(t.is_alive() for t in threads):
            td.frame()
            time.sleep(0.001)
        self.dir = first
        self.assertEqual(sorted(c for _, c in done.values())[0], 0)
        self.assertNotEqual(sorted(c for _, c in done.values())[1], 0)
        self.assertEqual(len(self.op().children), 3)

    def test_restart_of_the_bridge_keeps_the_session(self):
        self.sync()
        s = self.runtime.host.session
        for _ in range(3):
            quiet(install.restart)
        self.assertEqual(self.runtime.host.session, s)
        self.settled()
        names = [t.name for t in threading.enumerate() if t.name == "tdl-bridge-http"]
        self.assertEqual(len(names), 1)

    def test_reopened_project_needs_an_explicit_rebind(self):
        self.sync()
        old = self.runtime.host.session
        td.reopen()
        new = self.runtime.host.session
        self.assertNotEqual(old, new)
        self.fails(3, "earlier host session", "doctor")
        self.fails(3, "E712", "plan")
        self.fails(3, "E712", "sync", "adopt", "--confirm-session", old)
        self.ok("sync", "adopt", "--confirm-session", new)
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.assertEqual(len(self.sync()), 1)
        self.settled()

    def test_a_write_from_an_earlier_session_is_still_known(self):
        self.plan()
        self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        td.reopen()
        v = self.fails(5, "session", "recover")
        self.assertEqual(v["requests"][0]["status"], "applied")
        self.assertFalse(os.path.exists(os.path.join(self.dir, ".tdl/sessions/stage/base.json")))
        # The way out: the request is closed without a base, then the marked operators are taken over explicitly.
        self.assertEqual(self.ok("recover")["requests"], [])
        self.fails(3, "E731", "plan")
        self.ok("sync", "adopt", "--existing", "--confirm-session", self.runtime.host.session)
        self.settled()


class Adoption(Rig):
    def test_existing_operators_are_taken_over_explicitly(self):
        a, b = self.sandbox().create("constantCHOP", "source1"), self.op().create("mathCHOP", "scale1")
        self.op().create("noiseCHOP", "mine")
        a.par.const0value.val, b.par.gain.val = 0.25, 2.0
        b.inputConnectors[0].connect(a.outputConnectors[0])
        self.fails(3, "E731", "plan")
        p = quiet(install.adopt_preview)
        self.assertEqual([(o["name"], o["id"], o["adoptable"]) for o in p["operators"]], [(n, "main/" + n, True) for n in ("mine", "scale1", "source1")])
        self.assertEqual(a.storage, {})
        quiet(install.adopt, ["source1", "scale1"])
        s = self.runtime.host.session
        self.source('  (let [src (td/constantCHOP :id "source1" :const0value 0.25) scaled (td/mathCHOP :id "scale1" :inputs [src] :gain 9.0)] (outputs :v scaled))')
        self.fails(3, "differences", "sync", "adopt", "--existing", "--confirm-session", s)
        self.edit_file("src/main.tdl", ":gain 9.0", ":gain 2.0")
        self.ok("sync", "adopt", "--existing", "--confirm-session", s)
        self.settled()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 5.0")
        self.sync()
        self.assertEqual(b.par.gain.val, 5.0)
        quiet(install.unadopt, ["source1", "scale1"])
        self.assertEqual((a.storage, a.tags, a.valid), ({}, set(), True))


class Token(Rig):
    SECRET = "correct-horse-battery-staple"
    token_env = "TDL_BRIDGE_TOKEN"
    environment = {"TDL_BRIDGE_TOKEN": SECRET}

    def prepare(self):
        self.edit_file("tdl.toml", "timeout_ms = 10000", 'timeout_ms = 10000\ntoken_env = "TDL_BRIDGE_TOKEN"')
        folder = os.path.join(self.tmp, ".config", "tdl")
        os.makedirs(folder)
        self.hosts = os.path.join(folder, "hosts.toml")
        self.bind(self.url)
        os.environ["TDL_BRIDGE_TOKEN"] = self.SECRET
        self.addCleanup(os.environ.pop, "TDL_BRIDGE_TOKEN", None)
        super().prepare()

    def bind(self, url):
        with open(self.hosts, "w", encoding="utf-8") as f:
            f.write('[[host]]\nurl = "%s"\ntoken_env = "TDL_BRIDGE_TOKEN"\n' % url)

    def test_the_same_graph_with_a_token_and_no_secret_anywhere(self):
        self.assertEqual(self.ok("doctor")["authentication"], "shared token")
        self.sync()
        self.assertEqual(self.op("result1")._value(), 0.5)
        self.settled()
        jobs = self.runtime.dispatcher.executed
        for wrong in ("wrong-secret-of-the-same-size", self.SECRET + "x"):
            self.fails(2, "401", "doctor", env={"TDL_BRIDGE_TOKEN": wrong})
        for broken in ("", "two words", "line\nbreak"):
            self.fails(2, "E801", "doctor", env={"TDL_BRIDGE_TOKEN": broken})
        self.assertEqual(self.runtime.dispatcher.executed, jobs)
        quiet(install.inspect)
        for folder, _, files in os.walk(self.tmp):
            for name in files:
                if name != "hosts.toml":
                    with open(os.path.join(folder, name), "rb") as f:
                        self.assertNotIn(self.SECRET.encode(), f.read(), name)
        self.assertNotIn(self.SECRET, json.dumps(self.runtime.report()))
        self.assertNotIn(self.SECRET, self.stderr)

    def test_rotation_and_return_to_anonymous(self):
        os.environ["TDL_BRIDGE_TOKEN"] = "a-new-secret-after-rotation"
        quiet(install.restart)
        self.fails(2, "401", "doctor")
        self.ok("doctor", env={"TDL_BRIDGE_TOKEN": "a-new-secret-after-rotation"})
        self.edit_file("tdl.toml", 'token_env = "TDL_BRIDGE_TOKEN"', "")
        self.fails(2, "401", "doctor")
        td.op("/tdl_bridge").par.Tokenenv.val = ""
        quiet(install.restart)
        self.ok("doctor")
        self.edit_file("tdl.toml", "timeout_ms = 10000", 'timeout_ms = 10000\ntoken_env = "TDL_BRIDGE_TOKEN"')
        self.fails(2, "authentication is off", "doctor")

    def test_a_broken_setting_never_means_anonymous(self):
        for value in (None, "", "short"):
            os.environ.pop("TDL_BRIDGE_TOKEN", None)
            if value is not None:
                os.environ["TDL_BRIDGE_TOKEN"] = value
            with self.assertRaises(Exception) as e:
                quiet(install.restart)
            self.assertIn("Tokenenv", str(e.exception))
            self.fails(2, "cannot connect", "doctor")

    def test_a_checkout_cannot_redirect_the_token(self):
        if self.url.startswith("http://127."):
            self.edit_file("tdl.toml", self.url, "http://10.9.8.7:9876/mcp")
        else:
            self.bind("http://10.9.8.7:9876/mcp")
        self.fails(2, "is not confirmed", "doctor")


class Addresses(Rig):
    def test_urls_that_are_never_contacted(self):
        good = self.url
        for url in (
            "https://192.168.1.100:9876/mcp", "http://8.8.8.8:9876/mcp", "http://0.0.0.0:9876/mcp", "http://user@192.168.1.100:9876/mcp",
            "http://192.168.1.100:9876/mcp?x=1", "http://192.168.1.100:9876/mcp#x", "http://192.168.1.100/mcp", "http://192.168.1.100:9876/",
            "http://192.168.1.100:09876/mcp", "http://192.168.1.100:99999/mcp", "http://169.254.1.1:9876/mcp", "http://172.32.0.1:9876/mcp",
            "http://example.com:9876/mcp", "http://192.168.001.100:9876/mcp",
        ):  # fmt: skip
            self.edit_file("tdl.toml", good, url)
            code, v = self.tdl("doctor")
            self.assertEqual((code, v["checks"][0]["code"]), (2, "E801"), (url, v))
            self.edit_file("tdl.toml", url, good)


if __name__ == "__main__":
    unittest.main()
