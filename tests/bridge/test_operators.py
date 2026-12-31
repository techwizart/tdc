"""What single operators need: wires, numbered parameters, shaders with their uniforms, and parameters that name several operators."""
import json
import os
import shutil
import unittest

from rig import Rig, approving, td


class Components(Rig):
    full_catalog = True

    def test_an_operator_without_the_wire_it_needs_is_found(self):
        loop = """(let [p (td/constantTOP :id "p") r (rec [[t TOP] (td/feedbackTOP :id "t" %s :top (ref m)) [m TOP] (td/compositeTOP :id "m" :inputs [p t] :operand "add")] m)]
                  (outputs :r r))"""
        # The numbers were asked from another build than that of the catalog, so they only warn and name both.
        self.source(loop % "")
        self.assertIn("feedbackTOP needs at least 1 wire(s), found 0; that is known for", json.dumps(self.ok("check")["diagnostics"]))
        self.source('(outputs :b (td/blurTOP :id "b"))')
        found = json.dumps(self.ok("check")["diagnostics"])
        self.assertIn("blurTOP needs at least 1 wire(s), found 0; that is known for TouchDesigner 2025.33230 Windows, not for 2025.33550 Windows", found)
        # Where nobody counted, the program looks right, and the host refuses it before anything changes.
        schemas = os.path.join(self.tmp, "schemas")
        shutil.copytree(self.env["TDL_SCHEMAS"], schemas)
        catalog = os.path.join(schemas, "td-2025.33550-windows.json")
        with open(catalog, encoding="utf-8") as f:
            c = json.load(f)
        del c["classes"]["blurTOP"]["inputs"]
        with open(catalog, "w", encoding="utf-8") as f:
            json.dump(c, f)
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

    def test_an_operator_elsewhere_in_the_project_is_named_by_its_full_path(self):
        """The way that the guide shows. Nothing there is changed, and one that does not exist is refused before anything is written."""
        body = '(let [r (td/renderTOP :id "r" :camera (ref (external "/project1/eye" td/cameraCOMP :reads :none)))] (outputs :v r))'
        self.source(body)
        self.fails(3, "cannot refer to /project1/eye", "send")
        self.assertEqual(self.inside(), [])
        eye = td.op("/project1").create("cameraCOMP", "eye")
        self.sync()
        self.assertEqual((self.op("r").par.camera.val, eye.storage), ("/project1/eye", {}))
        self.settled()

    def test_a_menu_without_items_refuses_nothing(self):
        body = '(let [k (td/constantCHOP :id "k") l (td/%s :id "%s" :inputs [k] :%s "%s")] (outputs :l l))'
        # The host lists no items for the first one, so nobody knows that the word is wrong. For the second one it does.
        self.source(body % ("lagCHOP", "l", "lagunit", "seconds"))
        self.sync()
        self.assertEqual(self.op("l").par.lagunit.val, "seconds")
        self.settled()
        self.source(body % ("mathCHOP", "m", "preop", "nonsense"))
        self.fails(1, "does not take the value 'nonsense'", "send", "--approve", "delete:main/l")

    def test_another_class_needs_another_id(self):
        body = '(let [k (td/constantCHOP :id "k") m (td/%s :id "%s" :inputs [k])] (outputs :m m))'
        self.source(body % ("mathCHOP", "m"))
        self.ok("send")
        self.source(body % ("nullCHOP", "m"))
        self.assertIn("Give main/m a new :id", self.fails(3, "class", "send")["next"])
        self.source(body % ("nullCHOP", "n"))
        self.ok("send", "--approve", "delete:main/m")
        self.assertEqual(sorted(o.name for o in self.inside()), ["k", "n"])

    def test_a_wrong_number_of_instances_never_reaches_touchdesigner(self):
        self.source('(let [g (td/geometryCOMP :id "g" :instancing true :instancecountmode "manual" :numinstances -3)] (outputs :g g))')
        before = self.writes()
        self.fails(1, "at least 0", "send")
        self.assertEqual((self.writes(), self.inside()), (before, []))

    # ---- shaders

    SHADER = """(module stage)
(define-syntax shade
  (syntax-rules ()
    ((_ image :id name :uSpeed s :uSteps n :uTint [r g b] :uTime t)
     (td/glslTOP :id name :inputs [image] :mode "vertexpixel" :pixeldat (ref (td/textDAT :id (str "/" name "/code") :content (asset "shade.frag")))
       :vec [{:name "uSpeed" :valuex s} {:name "uSteps" :valuex n} {:name "uTint" :valuex r :valuey g :valuez b} {:name "uTime" :valuex t}]))))
(defpatch main []
  (component [speed (slider 0.5 0.0 2.0) steps (slider 3 1 8) tint (color 1.0 0.4 0.2)]
    (let [size (td/constantTOP :id "size") clock (td/constantCHOP :id "clock" :const0value 0.5)
          box (component (shade size :id "look" :uSpeed speed :uSteps steps :uTint [(get tint :r) (get tint :g) 0.0] :uTime (channel clock 0)))]
      (outputs :v box))))
"""

    SHADE = """uniform float uSpeed; uniform float uSteps; uniform vec3 uTint; uniform float uTime; out vec4 c;
void main() { c = vec4(uTint * uSpeed * uSteps, uTime); }
"""

    def shaded(self):
        self.write_file("shade.frag", self.SHADE)
        self.write_file("src/main.tdl", self.SHADER)
        return self.ok("send")

    def test_controls_drive_a_shader_directly_and_the_shader_can_go(self):
        v = self.shaded()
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
        self.write_file("shade.frag", "uniform float uSpeed; uniform vec3 uTint; uniform float uTime; out vec4 c;\nvoid main() { c = vec4(uTint * uSpeed, uTime); }\n")
        self.write_file("src/main.tdl", self.SHADER.replace(" :uSteps n", "").replace(' {:name "uSteps" :valuex n}', "").replace(" :uSteps steps", ""))
        self.ok("send")
        self.assertEqual([look.par["vec%dname" % i].val for i in range(look.seq.vec.numBlocks)], ["uSpeed", "uTint", "uTime"])
        self.settled()
        # The box with the shader goes, together with what TouchDesigner docked there. Nothing is sent before that is approved.
        self.source('(let [size (td/constantTOP :id "size")] (outputs :v size))')
        writes = self.writes()
        v = self.fails(3, "delete:main/box/@/look", "send")
        self.assertEqual((v["sent"], self.writes()), (False, writes))
        self.ok("send", *approving(v["approvals_missing"]))
        self.assertEqual([o.name for o in self.inside()], ["size"])
        self.settled()

    def test_a_shader_with_too_many_inputs_is_found(self):
        text = """(module stage)
(defpatch main []
  (let [size (td/constantTOP :id "size")]
    (outputs :v (td/glslTOP :id "look" :inputs [%s] :pixeldat (ref (td/textDAT :id "code" :content (asset "shade.frag")))))))
"""
        self.write_file("shade.frag", "out vec4 c;\nvoid main() { c = vec4(1.0); }\n")
        for n in (4, 3):
            self.write_file("src/main.tdl", text % " ".join(["size"] * n))
            # Another build told the number, so it is a warning here.
            self.assertEqual(n == 4, "glslTOP accepts at most 3 wires, found 4" in json.dumps(self.ok("check")["diagnostics"]))

    def test_verify_names_what_is_wrong_and_what_stands_still(self):
        self.fails(2, "send it first", "verify")
        self.shaded()
        v = self.ok("verify", "box/look")
        self.assertEqual((v["network_is_the_program"], v["errors"], v["warnings"], v["small_images"]), (True, [], [], []))
        self.assertEqual((v["signals"], v["outputs"][0]["moves"]), ({"move": [], "stand_still": ["clock"], "only_zero": []}, False))
        look = self.op("box/look")
        # An operator may have this size by itself, so it is named and nothing more.
        look.width = look.height = 256
        self.assertEqual(self.ok("verify", "box/look")["small_images"][0]["name"], "box/look")
        look.warnings = lambda recurse=False: "Warning: the shader has compile errors"
        look.compileResult = "Pixel Shader Compile Results:\nERROR: %s:2: 'nope' : undeclared identifier\n" % self.op("box/look_code").path
        look.width = look.height = 128
        self.op("clock").par.const0value.val = 0.0
        v = self.fails(1, "nope", "verify", "box/look")
        self.assertEqual(v["warnings"][0]["compiler"], ["ERROR: shade.frag:2: 'nope' : undeclared identifier"])
        self.assertEqual((v["small_images"][0]["name"], v["signals"]["only_zero"], v["network_is_the_program"]), ("box/look", ["clock"], True))

    SCRIPT = """  (let [code (td/textDAT :id "a_code" :content (asset "make.py"))
        made (td/scriptCHOP :id "made" :callbacks (ref code))
        next (td/nullCHOP :id "next" :inputs [made])]
    (outputs :v next))"""

    def scripted(self, body):
        self.write_file("make.py", "def onCook(scriptOp):\n    %s\n" % body)
        self.source(self.SCRIPT)
        self.edit_file("tdl.toml", "[target.stage]", '[policy]\nlevel = "declared"\n[[policy.assets]]\npath = "make.py"\n\n[target.stage]')

    def test_an_exception_in_a_callback_is_an_error(self):
        self.scripted("raise ValueError('boom')")
        self.sync()
        # Nothing ran yet, so nothing is wrong yet.
        self.assertEqual(self.ok("observe", "made")["operators"][0]["script_errors"], [])
        v = self.fails(1, "ValueError: boom", "verify")
        self.assertEqual([e["text"].count("boom") for e in v["errors"]], [1], "one error is told once")
        # TouchDesigner notes it at the code. Whoever looks at the operator that runs it sees it as well, once.
        for name in ("made", "a_code"):
            o = self.ok("observe", name, "--cook")["operators"][0]
            self.assertEqual((o["errors"], len(o["script_errors"])), ("", 1), name)
            self.assertIn("ValueError: boom", o["script_errors"][0])
        self.assertEqual(self.ok("observe", "next")["operators"][0]["script_errors"], [])
        # What `errors` says already is not said again.
        self.op("a_code").errors = lambda recurse=False: "Error: " + self.op("a_code").scriptErrors().split("Error: ", 1)[1].split("\nWarning")[0]
        self.assertEqual(self.ok("observe", "a_code")["operators"][0]["script_errors"], [])
        self.assertEqual([e["text"].count("boom") for e in self.fails(1, "boom", "verify")["errors"]], [1])
        # Other code is another matter.
        del self.op("a_code").errors
        self.write_file("make.py", "def onCook(scriptOp):\n    pass\n")
        self.approve_all()
        self.assertEqual(self.ok("verify")["errors"], [])

    def test_silence_of_an_older_bridge_is_no_success(self):
        self.scripted("raise ValueError('boom')")
        self.sync()
        look = self.runtime.host.look
        self.runtime.host.look = lambda *a: {k: v for k, v in look(*a).items() if k != "script_errors"}
        v = self.fails(1, "3.2.0 or newer", "verify")
        self.assertEqual((v["errors"], v["network_is_the_program"]), ([], True))
        # Without Python there is nothing that it could have missed.
        self.source('(outputs :v (td/constantCHOP :id "k"))')
        self.approve_all()
        self.assertNotIn("not_checked", self.ok("verify"))

    # ---- several operators in one parameter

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



if __name__ == "__main__":
    unittest.main()
