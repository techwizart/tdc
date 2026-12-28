"""Wires between components from top to bottom, content that the program writes, loops that wait a frame and opaque values, all the way through the
real client and the production bridge."""
import json
import unittest

from rig import Rig, approving, fake_td, td  # isort: skip
from bridge import canon, feasible, form, settings, snapshot


def scope(plan):
    return settings.Scope(plan["project"], plan["root"])


def planned(rig):
    """The plan that `tdl plan` made last."""
    with open(rig.change, encoding="utf-8") as f:
        return json.load(f)["plan"]


def prepare(rig, plan=None):
    """The checks of the bridge alone, without those of the client."""
    plan, host = plan or planned(rig), rig.runtime.host
    return feasible.prepare(host, scope(plan), plan, snapshot.build(host, scope(plan), rig.runtime.settings.limits))


SCENE = """(let [body (td/nullCOMP :id "body")
      arm (component :class geometryCOMP :initial :empty :under (ref body) (let [a (td/nullCOMP :id "a") b (td/geometryCOMP :id "b" :under (ref a))] {:b b}))
      eye (td/cameraCOMP :id "eye"%s)]
  (outputs :eye eye))"""


class Hierarchy(Rig):
    def above(self, name):
        up = self.op(name)._above
        return None if up is None else up.name

    def test_a_component_goes_under_another_one_and_away_again(self):
        self.source(SCENE % " :under (ref arm)")
        self.approve_all()
        self.assertEqual([self.above(n) for n in ("body", "arm", "eye", "arm/b")], [None, "body", "arm", "a"])
        self.settled()
        self.source(SCENE % " :under (ref body)")
        self.assertEqual([(o["field"], o["mode"], o["after"]) for o in self.sync()], [("@under", "reference", "main/body")])
        self.assertEqual(self.above("eye"), "body")
        self.source(SCENE % "")
        self.sync()
        self.assertIsNone(self.above("eye"))
        self.settled()

    def test_two_components_change_places(self):
        body = '(let [%s] (outputs :v a))'
        a, b = '%s (td/nullCOMP :id "%s")', '%s (td/nullCOMP :id "%s" :under (ref %s))'
        self.source(body % (a % ("b", "b") + " " + b % ("a", "a", "b")))
        self.sync()
        self.source(body % (a % ("a", "a") + " " + b % ("b", "b", "a")))
        self.sync()
        self.assertEqual((self.above("a"), self.above("b")), (None, "a"))
        self.settled()

    def test_a_wire_of_a_person_is_an_edit(self):
        self.source(SCENE % "")
        self.approve_all()
        self.op("eye").inputCOMPConnectors[0].connect(self.op("body").outputCOMPConnectors[0])
        # The program does not name it, so it stays.
        self.settled()
        self.assertEqual(self.above("eye"), "body")
        self.source(SCENE % " :under (ref arm)")
        self.fails(3, "main/eye#par.@under", "plan")
        self.ok("sync", "resolve", "main/eye#par.@under", "live")
        self.settled()
        # The one above does not go while another one hangs on it.
        self.source('(let [eye (td/cameraCOMP :id "eye")] (outputs :eye eye))')
        self.fails(3, "eye stands under it", "plan")

    def test_a_failure_leaves_nothing_hanging_in_the_air(self):
        body = '(let [m (td/constantCHOP :id "m" :const0value %s) ' + SCENE[len("(let ["):-1].replace("(outputs", "(outputs :m m") + ")"
        self.source(body % ("2.0", " :under (ref arm)"))
        self.approve_all()
        self.source(body % ("3.0", " :under (ref body)"))
        self.plan()
        td.hooks["normalize"] = lambda p, v: 1 / 0 if p.name == "const0value" else v
        self.fails(5, "E721", *self.apply_args())
        self.assertEqual(self.above("eye"), "arm")
        # What cannot be brought back is told.
        self.plan()
        connect, fake_td.Hanger.connect = fake_td.Hanger.connect, lambda self, target: 1 / 0
        self.fails(5, "not under its component again: eye", *self.apply_args())
        fake_td.Hanger.connect = connect
        self.assertIsNone(self.above("eye"))
        self.op("eye").inputCOMPConnectors[0].connect(self.op("arm").outputCOMPConnectors[0])
        td.hooks.clear()
        # No conflict: nobody moved it.
        self.sync()
        self.assertEqual((self.above("eye"), self.op("m").par.const0value.val), ("body", 3.0))
        self.settled()

    def test_who_hangs_there_is_a_user(self):
        self.source('(let [body (td/nullCOMP :id "body") x (td/constantCHOP :id "x")] (outputs :x x))')
        self.sync()
        mine = self.op().create("cameraCOMP", "mine")
        mine.inputCOMPConnectors[0].connect(self.op("body").outputCOMPConnectors[0])
        self.source('(let [x (td/constantCHOP :id "x")] (outputs :x x))')
        self.fails(3, "still used by", "plan")

    def test_what_the_bridge_refuses(self):
        self.source(SCENE % " :under (ref arm)")
        self.plan()
        plan = planned(self)
        plan["approvals"] = plan["approvals_required"]
        make = {o["id"]: o for o in plan["operations"]}
        for i, v, code in [
            ("main/eye", {"mode": "reference", "target": "main/eye"}, "E731"),
            ("main/eye", {"mode": "reference", "target": "external:nobody"}, "E731"),
            ("main/eye", {"mode": "reference", "target": "main/arm/@/a"}, "E731"),
            ("main/eye", {"mode": "constant", "value": "body"}, "E731"),
            # In a circle.
            ("main/body", {"mode": "reference", "target": "main/eye"}, "E410"),
        ]:
            old = dict(make[i]["params"])
            make[i]["params"]["@under"] = v
            with self.assertRaises(form.Denied, msg=str(v)) as e:
                prepare(self, plan)
            self.assertEqual(e.exception.code, code, v)
            make[i]["params"] = old



class Loops(Rig):
    """Loops that TouchDesigner documents, without anything opaque. The stand-in does not cook, so this is about what is sent and read back."""

    PROGRAMS = {
        "particles": """(let [start (td/pointgeneratorPOP :id "start")
            loop (rec [[parts POP] (td/particlePOP :id "parts" :inputs [start] :targetpop (ref end))
                       [push POP] (td/forceradialPOP :id "push" :inputs [parts]) [end POP] (td/nullPOP :id "end" :inputs [push])] {:end end})]
          (outputs :v (get loop :end)))""",
        "bones": """(let [goal (td/nullCOMP :id "goal" :tx 2.0)
            arm (rec [[hip td/boneCOMP] (td/boneCOMP :id "hip" :rx (channel ik "hip:rx"))
                      [knee td/boneCOMP] (td/boneCOMP :id "knee" :under (ref hip) :rx (channel ik "knee:rx"))
                      [ik CHOP] (td/inversekinCHOP :id "ik" :boneroot (ref hip) :boneend (ref knee) :endaffector (ref goal))] {:ik ik})]
          (outputs :v (get arm :ik)))""",
        "panel": """(let [all (rec [[box td/containerCOMP] (td/containerCOMP :id "box" :top (ref img))
                                    [mouse CHOP] (td/panelCHOP :id "mouse" :component (ref box))
                                    [img TOP] (td/constantTOP :id "img" :colorr (channel mouse 0))] {:img img})]
          (outputs :v (get all :img)))""",
        "each other": """(let [both (rec [[a COMP] (td/geometryCOMP :id "a" :tx (td-expr F32 :reads {:b (ref b)} :body (param :b :ty)) :tz 3.0)
                                         [b COMP] (td/geometryCOMP :id "b" :tx (td-expr F32 :reads {:a (ref a)} :body (param :a :tz)))] {:a a :b b})]
          (outputs :a (get both :a) :b (get both :b)))""",
        "depth": """(let [r (td/renderTOP :id "r") d (td/depthTOP :id "d" :op (ref r))] (outputs :v d))""",
    }

    def test_documented_loops_are_sent_and_come_back(self):
        for name, body in self.PROGRAMS.items():
            with self.subTest(name):
                self.source('(outputs :none (td/textDAT :id "none"))')
                self.approve_all()
                self.source(body)
                self.approve_all()
                self.settled()
                live, out = self.tmp + "/live.json", self.tmp + "/imported"
                self.ok("snapshot", "--out", live)
                with open(self.ok("import", live, "--out", out, "--replace")["source"], encoding="utf-8") as f:
                    text = f.read()
                self.assertNotIn("opaque", text)
                self.assertNotIn("keep-observed", text)
                self.write_file("src/main.tdl", text)
                self.assertEqual(self.plan()["operations"], [], text)


class Content(Rig):
    BODY = """(let [t (td/tableDAT :id "t" :content %s) n (td/textDAT :id "n" :content "a = 1\\n")
      e (td/executeDAT :id "e" :content "def onStart():\\n    return\\n" :active false) d (td/oscinDAT :id "d" :callbacks (ref n))]
  (outputs :t t :e e :d d))"""

    def test_texts_and_tables(self):
        self.source(self.BODY % '[["name" "value"] ["a" ""] ["" ""]]')
        self.sync()
        self.assertEqual(self.op("t").rows(val=True), [["name", "value"], ["a", ""], ["", ""]])
        self.assertEqual((self.op("n").text, self.op("e").text), ("a = 1\n", "def onStart():\n    return\n"))
        self.assertEqual(self.op("d").par.callbacks.val, "n")
        self.settled()
        self.source(self.BODY % "[]")
        self.assertEqual([o["kind"] for o in self.sync()], ["SetContent"])
        self.assertEqual(self.op("t").rows(val=True), [])
        self.settled()
        # A person writes into it.
        self.op("t").text = "mine"
        self.settled()
        self.source(self.BODY % '[["x"]]')
        self.fails(3, "main/t#content", "plan")
        self.ok("sync", "resolve", "main/t#content", "source")
        self.sync()
        self.assertEqual(self.op("t").rows(val=True), [["x"]])

    def test_a_table_of_a_person_is_no_surprise(self):
        plain = '(outputs :t (td/tableDAT :id "t"%s))'
        self.source(plain % "")
        self.sync()
        self.op("t").text = "work\nof hours"
        # The program begins to write it, and somebody has to decide.
        self.source(plain % ' :content [["x"]]')
        self.fails(3, "main/t#content", "plan")
        self.source('(outputs :n (td/nullDAT :id "n" :inputs [(td/textDAT :id "s")]))')
        self.fails(3, "main/t", "plan")
        self.assertEqual(self.op("t").text, "work\nof hours\n")

    def test_a_table_too_large_to_read_is_a_conflict(self):
        body = '(outputs :t (td/tableDAT :id "t"%s))'
        self.source(body % ' :content [["a"]]')
        self.sync()
        self.source(body % ' :content [["b"]]')
        self.plan()
        big = "x\ty\tz\n" * 10000
        self.op("t")._text = big
        self.fails(3, "E710", *self.apply_args())
        with self.assertRaisesRegex(form.Denied, "cannot be read") as e:
            prepare(self)
        self.assertEqual(e.exception.code, "E702")
        for content in ("a", "b"):
            self.source(body % ' :content [["%s"]]' % content)
            c = self.fails(3, "main/t#content", "plan")["conflicts"][0]
            self.assertEqual((c["reason"], c["live"], c["choices"]), ("unreadable", {"unread": "too many"}, []))
        self.assertEqual(self.op("t")._text, big)
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        report = self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in")["report"]
        self.assertTrue([r for r in report if r.startswith("t: ") and "neither in the source nor in the overlay" in r], report)
        # A program that does not write it has nothing to decide.
        self.source(body % "")
        self.settled()

    def test_cells_that_hold_tabs_never_become_other_cells(self):
        self.source('(outputs :t (td/tableDAT :id "t"))')
        self.sync()
        self.op("t").rows = lambda val: [["a\tb"], ["c\td"]]
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in", "--module", "stage")
        with open(self.tmp + "/in/stage.tdl", encoding="utf-8") as f:
            self.assertNotIn(":content", f.read())

    LOGS = """(let [log (td/tableDAT :id "log") t (td/tableDAT :id "t" :content [["a"]]) m (td/constantCHOP :id "m" :const0value %s)] (outputs :log log :t t :m m))"""

    def test_what_scripts_write_does_not_stop_a_plan(self):
        self.source(self.LOGS % "1.0")
        self.sync()
        mine = self.op().create("tableDAT", "mine")
        note = self.op().create("textDAT", "note")
        self.source(self.LOGS % "2.0")
        self.plan()
        mine.appendRow(["one", "tab\there"])
        note.text = "two"
        self.op("log").appendRow(["three"])
        self.ok(*self.apply_args())
        self.settled()
        # The content that the program writes counts, also where the plan leaves it alone.
        self.source(self.LOGS % "3.0")
        self.plan()
        self.op("t").text = "b"
        n = self.writes()
        self.fails(3, "the text of main/t changed after planning", *self.apply_args())
        self.assertEqual((self.op("t").text, self.op("m").par.const0value.val, self.writes()), ("b\n", 2.0, n))

    def test_what_somebody_wrote_in_the_meantime_is_not_deleted(self):
        body = '(let [m (td/constantCHOP :id "m")%s] (outputs :m m))'
        self.source(body.replace("(outputs", "(outputs%s") % (' log (td/tableDAT :id "log") t (td/tableDAT :id "t" :content [["a"]]) n (td/textDAT :id "n")', " :log log :t t :n n"))
        self.sync()
        self.source(body % "")
        for name in ("t", "n"):
            need = self.plan()["approvals_missing"]
            self.plan(*approving(need))
            before = self.op(name).text
            self.op(name).text = "mine"
            self.fails(3, "somebody wrote into %s after planning" % name, *self.apply_args())
            self.op(name).text = before
        # A script goes on with its table until the end.
        self.plan(*approving(need))
        self.op("log").appendRow(["one"])
        self.ok(*self.apply_args())
        self.assertEqual([o.name for o in self.inside()], ["m"])

    def test_a_table_that_could_not_be_read_back_is_not_written(self):
        self.source('(outputs :t (td/tableDAT :id "t" :content (for [i (range 20001) :key i] [(str i)])))')
        self.edit_file("tdl.toml", "[target.stage]", "[budget]\nsteps = 10000000\nnodes = 1000000\n\n[target.stage]")
        self.fails(4, "at most 20000 cells", "send")
        self.assertEqual(self.inside(), [])

    def test_the_bridge_itself_refuses_text_where_none_belongs(self):
        self.source('(let [t (td/tableDAT :id "t" :content [["a" "b"]]) x (td/constantCHOP :id "x")] (outputs :t t :x x))')
        self.plan()
        plan = planned(self)
        look = lambda: prepare(self, plan)  # noqa: E731
        look()
        make = {o["id"]: o for o in plan["operations"]}
        for i, text, code in [("main/x", "import os", "E610"), ("main/t", "a\tb\nc", "E702"), ("main/t", "a\rb", "E702")]:
            old = make[i]["content"]
            make[i]["content"] = text
            with self.assertRaises(form.Denied, msg=text) as e:
                look()
            self.assertEqual(e.exception.code, code, text)
            make[i]["content"] = old

    def test_the_bridge_holds_a_plan_to_the_policy_that_it_states(self):
        self.source("""(let [a (td/constantCHOP :id "a") t (td/textDAT :id "t" :content "a = 1") x (td/constantCHOP :id "x" :const0value (channel a 0))
          o (td/constantCHOP :id "o" :const0value (opaque :bind "ipar.A.B"))] (outputs :t t :x x :o o))""")
        self.plan()
        plan = planned(self)
        operations = {o["id"]: o for o in plan["operations"]}
        a, t, x, o = (operations["main/" + n] for n in "atxo")
        rows = [
            ([a, t], ("native", "references"), ("declared", "open")), ([a, x], ("native",), ("references", "declared", "open")),
            ([a, o], ("native", "references", "declared"), ("open",)), ([a], (), ("native", "references", "declared", "open")),
        ]  # fmt: skip
        for some, no, yes in rows:
            plan["operations"], plan["result"] = some, {}
            for plan["policy"] in yes:
                prepare(self, plan)
            for plan["policy"] in (*no, "", "Open"):
                with self.assertRaises(form.Denied, msg=(some, plan["policy"])) as e:
                    prepare(self, plan)
                self.assertEqual(e.exception.code, "E610")
        # The same for what is there already.
        plan["policy"] = "open"
        self.sync()
        self.source("""(let [t (td/textDAT :id "t" :content "a = 2") m (td/constantCHOP :id "x" :const0value (bind (param (ref (external "/project1/desk" COMP)) :Level)))]
          (outputs :t t :x m))""")
        self.approve_all()
        self.source("""(let [t (td/textDAT :id "t" :content "a = 3") m (td/constantCHOP :id "x" :const0value (td-expr F32 :body 2.0))] (outputs :t t :x m))""")
        self.plan()
        plan = planned(self)
        prepare(self, plan)
        plan["policy"] = "native"
        for one in plan["operations"]:
            with self.assertRaisesRegex(form.Denied, "policy `native`"):
                prepare(self, dict(plan, operations=[one]))

    def test_a_python_parameter_with_code_is_new_code(self):
        self.source("""(let [a (component [hook (python "op('x')")] (td/constantCHOP :id "c")) b (with (component [hook (python)] (td/constantCHOP :id "c")) :hook "op('y')")
          c (component [hook (python)] (td/constantCHOP :id "c"))] (outputs :a a :b b :c c))""")
        self.edit_file("tdl.toml", "[target.stage]", '[policy]\nlevel = "open"\n\n[target.stage]')
        self.plan()
        plan = planned(self)
        plan["policy"] = "open"
        prepare(self, plan)
        plan["policy"] = "declared"
        with self.assertRaisesRegex(form.Denied, "Python parameter"):
            prepare(self, plan)
        for name, fine in (("a", False), ("b", False), ("c", True)):
            i = "main/%s/@" % name
            one = dict(plan, operations=[o for o in plan["operations"] if o["id"] == i], result={i: plan["result"][i]})
            if fine:
                prepare(self, one)
            else:
                with self.assertRaisesRegex(form.Denied, "Python parameter", msg=name):
                    prepare(self, one)
        self.sync()
        self.settled()

    def test_a_text_of_a_person_stays_below_the_open_policy(self):
        self.source('(let [n (td/textDAT :id "n" :content (asset "n.py")) m (td/constantCHOP :id "m" :const0value %s)] (outputs :n n :m m))' % "1.0")
        self.write_file("n.py", "a = 1")
        self.edit_file("tdl.toml", "[target.stage]", '[policy]\nlevel = "declared"\n[[policy.assets]]\npath = "n.py"\n\n[target.stage]')
        self.sync()
        self.op("n").text = "mine"
        self.settled()
        self.edit_file("src/main.tdl", "1.0", "2.0")
        self.sync()
        self.assertEqual((self.op("n").text, self.op("m").par.const0value.val), ("mine", 2.0))
        # In a new place only a listed file may bring it back.
        self.op().destroy()
        self.fails(1, "no listed file holds it", "plan")
        self.write_file("mine.py", "mine")
        self.edit_file("tdl.toml", 'path = "n.py"\n', 'path = "n.py"\n[[policy.assets]]\npath = "mine.py"\n')
        self.sync()
        self.assertEqual(self.op("n").text, "mine")

    def test_a_policy_keeps_text_out(self):
        self.source(self.BODY % "[]")
        self.edit_file("tdl.toml", "[target.stage]", '[policy]\nlevel = "declared"\n\n[target.stage]')
        self.fails(1, "E610", "check")


class Drivers(Rig):
    def test_a_bind_is_the_same_however_it_is_written(self):
        body = """(let [a (td/constantCHOP :id "a") m (td/constantCHOP :id "m" :const0value (bind (param (ref a) :%s)) :const1value %s)] (outputs :m m))"""
        self.source(body % ("const0value", "0.0"))
        self.sync()
        p = self.op("m").par
        p.const0value.bindExpr = other = "op('/project1/tdl_sandbox/a').par.const0value"
        self.settled()
        self.source(body % ("const0value", "1.0"))
        self.assertEqual([o["field"] for o in self.sync()], ["const1value"])
        self.assertEqual(p.const0value.bindExpr, other)
        self.source(body % ("rate", "1.0"))
        self.assertEqual([o["field"] for o in self.sync()], ["const0value"])
        self.assertEqual(p.const0value.bindExpr, "op('a').par.rate")
        self.settled()

    def test_a_loop_of_wires_through_an_operator_that_waits(self):
        self.source("""(let [start (td/constantCHOP :id "start")
          loop (rec [[fb CHOP] (td/feedbackCHOP :id "fb" :inputs [sum]) [sum CHOP] (td/mathCHOP :id "sum" :inputs [start fb])] {:sum sum})]
          (outputs :v (get loop :sum)))""")
        self.sync()
        self.assertEqual([[w[0].name for w in self.op(n)._row()] for n in ("sum", "fb")], [["start", "fb"], ["sum"]])
        self.settled()

    def test_opaque_values(self):
        body = """(let [a (td/constantCHOP :id "a") m (td/mathCHOP :id "m" :inputs [a] :gain (opaque :expression "%s") :postoff (opaque :bind "%s"))
          far (td/constantCHOP :id "far" :const0value (bind (param (ref (external "/project1/desk" COMP)) :Level)))] (outputs :m m :far far))"""
        self.source(body % ("op('a')[0] % 2", "ipar.Look.Gain"))
        self.sync()
        p = self.op("m").par
        self.assertEqual((p.gain.expr, p.postoff.bindExpr, self.op("far").par.const0value.bindExpr), ("op('a')[0] % 2", "ipar.Look.Gain", "op('/project1/desk').par.Level"))
        self.settled()
        self.source(body % ("op('a')[0] % 3", "ipar.Look.Offset"))
        self.assertEqual(sorted(o["mode"] for o in self.sync()), ["expression", "opaque"])
        self.settled()
        # The import says the same, and nothing is left to send.
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in", "--module", "stage")
        with open(self.tmp + "/in/stage.tdl", encoding="utf-8") as f:
            text = f.read()
        self.assertIn('(opaque :bind "ipar.Look.Offset")', text)
        self.write_file("src/main.tdl", text)
        self.settled()
        # What is no expression at all never reaches the network.
        self.source(body % ("1 +", "ipar.Look.Gain"))
        self.fails(1, "valid expression", "send")


if __name__ == "__main__":
    unittest.main()


class OwnConnectors(Rig):
    PROGRAM = """(let [t (td/constantTOP :id "t") c (td/constantCHOP :id "c")
        box (component :id "box" :inputs [%s]
              (let [in1 (td/inCHOP :id "in1" :connectorder 0.0) in2 (td/inTOP :id "in2" :connectorder 1.0) in3 (td/inTOP :id "in3" :connectorder 2.0)
                    a (td/nullCHOP :id "a" :inputs [in1]) b (td/compositeTOP :id "b" :inputs [in2 in3])
                    out1 (td/outCHOP :id "out1" :inputs [a] :connectorder 0.0) out2 (td/outTOP :id "out2" :inputs [b] :connectorder 1.0)] {:out1 out1 :out2 out2}))
        z (td/nullTOP :id "z" :inputs [(get box :out2)])]
      (outputs :z z))"""

    def wires(self, name):
        return [[(w.owner.name, w.index) for w in c.connections] for c in self.op(name).inputConnectors]

    def test_the_program_names_the_connectors_of_a_component(self):
        self.source(self.PROGRAM % "(none) t t")
        self.sync()
        self.settled()
        # The first connector is empty, one source feeds two, and nobody reads the first output.
        self.assertEqual((self.wires("box"), self.wires("z")[0]), ([[], [("t", 0)], [("t", 0)]], [("box", 1)]))
        self.assertEqual(sorted(k.name for k in self.op("box").children), ["a", "b", "in1", "in2", "in3", "out1", "out2"])
        ids = {k.name: k.id for k in self.op("box").children}
        # Another source moves a wire and nothing else.
        self.source(self.PROGRAM % "c (none) t")
        self.assertEqual({(o["kind"], o["id"]) for o in self.sync()}, {("SetInput", "main/box/@")})
        self.settled()
        self.assertEqual((self.wires("box"), {k.name: k.id for k in self.op("box").children}), ([[("c", 0)], [], [("t", 0)]], ids))
