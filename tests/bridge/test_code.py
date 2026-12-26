"""Code, data, comments and annotations through ordinary operators, all the way through the bridge."""
import json
import os
import unittest

from rig import Rig, approving, fake_td, td


class Code(Rig):
    def live(self):
        """The network after an import as source."""
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in", "--module", "stage", "--replace")
        with open(self.tmp + "/in/stage.tdl", encoding="utf-8") as f:
            return f.read()

    def data(self, name, text):
        path = os.path.join(self.dir, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)

    SHADERS = """(let [src (td/constantTOP :id "src")
      lib (td/textDAT :id "lib" :content (asset "glsl/lib.glsl"))
      code (td/textDAT :id "code" :content (asset "glsl/main.frag") :after [lib])
      multi (td/glslmultiTOP :id "multi" :inputs [src src] :pixeldat (ref code) :vec [{:name "uA" :valuex 0.25} {:name "uB" :valuex 2.0}])
      mat (td/glslMAT :id "mat" :pdat (ref code) :vec [{:name "uGain" :valuex 1.5}])]
      (outputs :v multi :m mat))"""

    def test_shaders_and_their_includes_arrive_letter_by_letter(self):
        lib, main = "// \u00fc\r\nfloat f() { return 1.0; }\n\n", "#include \"lib\"\n\tvoid main() {}  \n"
        self.data("glsl/lib.glsl", lib)
        self.data("glsl/main.frag", main)
        self.source(self.SHADERS)
        self.sync()
        self.assertEqual((self.op("lib").text, self.op("code").text), (lib, main))
        p = self.op("multi").par
        self.assertEqual((p.vec1name.val, p.vec1valuex.val, self.op("mat").par.vec0name.val), ("uB", 2.0, "uGain"))
        self.settled()
        # One uniform less takes its block away, and nothing starts again without a yes.
        self.edit_file("src/main.tdl", ' {:name "uB" :valuex 2.0}', "")
        self.ok("send")
        self.assertEqual(self.op("multi").seq.vec.numBlocks, 1)
        self.settled()
        text = self.live()
        self.assertIn("uGain", text)
        self.write_file("src/main.tdl", text)
        self.settled()

    def test_a_text_that_looks_like_code_stays_a_text(self):
        self.source('(outputs :v (td/textTOP :id "t" :text "= 5 + 5"))')
        self.sync()
        p = self.op("t").par.text
        self.assertEqual((p.val, p.mode, p.expr), ("= 5 + 5", fake_td.ParMode.CONSTANT, ""))
        self.settled()
        self.assertIn(':text "= 5 + 5"', self.live())

    def test_data_of_the_project_makes_operators(self):
        self.data("data/lamps.json", json.dumps([{"name": "left", "level": 0.5}, {"name": "right", "level": 0.75}]))
        self.source("""(outputs :v (separate-ports (for [lamp (asset-data "data/lamps.json") :key (get lamp :name)]
          (td/constantCHOP :id (get lamp :name) :const0value (get lamp :level)))))""")
        self.sync()
        self.assertEqual(sorted(o.par.const0value.val for o in self.inside()), [0.5, 0.75])
        self.settled()
        self.data("data/lamps.json", json.dumps([{"name": "left", "level": 0.25}, {"name": "right", "level": 0.75}]))
        self.assertEqual([(o["field"], o["after"]) for o in self.sync()], [("const0value", 0.25)])
        # The file is a part of the build, stays inside the project, and a stricter policy wants it listed.
        self.assertIn("data/lamps.json", json.dumps(self.ok("check")["inputs"]))
        self.edit_file("src/main.tdl", "data/lamps.json", "../lamps.json")
        self.fails(1, "inside the project", "check")
        self.edit_file("src/main.tdl", "../lamps.json", "data/lamps.json")
        self.write_file("tdl.toml", self.read_file("tdl.toml") + '\n[policy]\nlevel = "references"\n')
        self.fails(1, "not listed", "check")
        self.write_file("tdl.toml", self.read_file("tdl.toml") + '[[policy.assets]]\npath = "data/lamps.json"\n')
        self.ok("check")

    def test_comments_and_colors_belong_to_the_program_that_names_them(self):
        body = '(outputs :v (td/constantCHOP :id "a"%s))'
        self.source(body % "")
        self.sync()
        self.op("a").comment = "mine"
        self.settled()
        # What a person wrote is not replaced in silence.
        self.source(body % ' :flags {:comment "main level" :color "#33aa66"}')
        self.fails(3, "comment", "send")
        self.ok("sync", "resolve", "main/a#par.@flag.comment", "source")
        self.ok("send")
        self.assertEqual((self.op("a").comment, [round(x * 255) for x in self.op("a").color]), ("main level", [0x33, 0xAA, 0x66]))
        self.settled()
        self.assertIn(':comment "main level"', self.live())
        self.source(body % ' :flags {:comment "main level" :color "green"}')
        self.fails(1, "#33aa66", "send")
        with self.bridge_without("looks"):
            self.fails(4, "needs version 2.19", "plan")

    def test_an_annotation_has_its_texts(self):
        body = '(let [a (td/constantCHOP :id "a") n (td/annotateCOMP :id "n" :Titletext "Sound" :Bodytext "%s")] (outputs :v a))'
        self.source(body % "from the desk")
        self.sync()
        self.assertEqual((self.op("n").par.Titletext.val, self.op("n").par.Bodytext.val), ("Sound", "from the desk"))
        self.settled()
        self.source(body % "from the stage")
        self.ok("send", *approving(self.ok("plan")["approvals_missing"]))
        self.assertEqual(self.op("n").par.Bodytext.val, "from the stage")
        self.settled()
        self.assertIn(':Titletext "Sound"', self.live())
        self.source('(outputs :v (td/annotateCOMP :id "n" :Titeltext "x"))')
        self.fails(1, "Titletext", "check")

    def test_keyframes_are_tables(self):
        """The tables of an Animation COMP are ordinary ones; what TouchDesigner plays from them needs a real one."""
        self.source("""(let [anim (component :id "anim" :class animationCOMP :as self :initial :empty
          (let [channels (td/tableDAT :id "channels" :content [["name" "id"] ["fade" "0"]])
                keys (td/tableDAT :id "keys" :content (for [k [["1" "0"] ["60" "1"]] :key (at k 0)] ["0" (at k 0) (at k 1)]))
                play (td/keyframeCHOP :id "play" :animation (ref self))]
            {:out play}))] (outputs :v (get anim :out)))""")
        self.ok("send")
        self.assertEqual(self.op("anim/keys").rows(val=True), [["0", "1", "0"], ["0", "60", "1"]])
        self.settled()

    def test_a_component_around_an_operator_is_called_as_touchdesigner_reads_it(self):
        """Dots alone start at the operator itself, names in the network around it: measured in build 2025.33230."""
        self.source("""(let [box (component :id "box" :as outer
                  (let [near (td/infoCHOP :id "near" :op (ref outer))
                        deep (component :id "deep" (let [far (td/infoCHOP :id "far" :op (ref outer))] {:f far}))]
                    {:n near :d deep}))]
            (outputs :v (get box :n)))""")
        self.sync()
        self.assertEqual((self.op("box/near").par.op.val, self.op("box/deep/far").par.op.val), ("../box", "../../box"))
        self.settled()
        # The same components, as a person writes them.
        for n, text in (("box/near", ".."), ("box/deep/far", "../..")):
            self.op(n).par.op.val = text
        self.settled()
        # One level less is another component.
        self.op("box/deep/far").par.op.val = ".."
        self.assertIn("main/box/@/deep/@/far", str(self.ok("sync", "pull", "--dry-run")))


if __name__ == "__main__":
    unittest.main()
