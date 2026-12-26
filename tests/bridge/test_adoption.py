"""Networks that people made or changed: taking them over, operators of theirs between ours, identities through an import. The program and the bridge are real."""
import json
import os
import shutil
import unittest

from rig import Rig, approving, fake_td, td  # isort: skip

PM = fake_td.ParMode


def digest(o):
    """Everything about an operator but the mark of the bridge."""
    pars = {p.name: (p.mode, p.val, p.expr, p.bindExpr) for p in o.pars("*")}
    wires = [None if w is None else (w[0].path, w[1]) for w in o._row()]
    return (o.OPType, o.id, pars, wires, o.nodeX, o.nodeY, str(o.comment), o.color, sorted(t for t in o.tags if not t.startswith("tdl:")),
            {k: v for k, v in o.storage.items() if k != "tdl_bridge"}, o.text if o.isDAT else None, [digest(c) for c in o.children])  # fmt: skip


class Adoption(Rig):
    full_catalog = True

    def network(self):
        """What somebody built by hand: a chain, a component with connectors, a nested one, custom parameters, an export and a clone."""
        s = self.sandbox()
        make = lambda kind, name, up=s: up.create(kind, name)  # noqa: E731
        wire = lambda a, b, k=0: b.inputConnectors[k].connect(a.outputConnectors[0])  # noqa: E731
        lfo, noise, out = make("lfoCHOP", "lfo1"), make("noiseCHOP", "noise1"), make("nullCHOP", "out1")
        rig = make("baseCOMP", "rig")
        enter, amp, leave = make("inCHOP", "in1", rig), make("mathCHOP", "amp", rig), make("outCHOP", "out1", rig)
        inner = make("baseCOMP", "inner", rig)
        make("constantCHOP", "k", inner).par.const0value.val = 3.0
        wire(enter, amp)
        wire(amp, leave)
        wire(noise, rig)
        wire(rig, out)
        rig.appendCustomPage("Rig").appendFloat("Speed")
        rig.par.Speed.val = 3.0
        amp.par.gain.expr = "parent().par.Speed"
        noise.par.amp.expr = "op('lfo1')[0]"
        noise.par.period.mode = PM.EXPORT
        noise.par.period.__dict__.update(exportOP=lfo, exportSource=None)
        out.comment, out.color, out.tags, out.nodeX = "made on tour", (1.0, 0.0, 0.0), {"show"}, 777
        make("baseCOMP", "copy").par.clone.val = "rig"
        self.tdl("doctor")
        return s

    def imported(self, *adopt):
        live, out = os.path.join(self.tmp, "live.json"), os.path.join(self.tmp, "imported")
        self.ok("snapshot", "--out", live, *[x for n in adopt for x in ("--adopt", n)])
        v = self.ok("import", live, "--out", out, "--replace")
        with open(v["source"], encoding="utf-8") as f:
            text = f.read()
        self.write_file("src/main.tdl", text)
        return text, v["report"]

    def send(self, *adopt, tokens=None):
        """Plans, checks that it asks for exactly these approvals, and sends."""
        more = [x for n in adopt for x in ("--adopt", n)]
        p = self.plan(*more)
        if tokens is not None:
            self.assertEqual(p["approvals_missing"], sorted(tokens))
        self.ok("send", *more, *approving(p["approvals_missing"]))
        return p

    # ---- taking over

    def test_a_network_that_somebody_built_is_taken_over_as_it_is(self):
        s = self.network()
        before = digest(s)
        text, report = self.imported("*")
        self.assertIn('(component :id "rig"', text, report)
        self.assertIn('(component :id "inner"', text, report)
        # Without a word nothing in a network of somebody else is touched, and the refusal says how to go on.
        v = self.fails(3, "E731", "plan")
        self.assertIn("--adopt", json.dumps(v))
        p = self.plan("--adopt", "*")
        self.assertEqual({o["kind"] for o in p["operations"]}, {"AdoptNode"}, [o for o in p["operations"] if o["kind"] != "AdoptNode"])
        self.assertEqual(p["approvals_missing"], sorted("adopt:main/%s" % n for n in ("copy", "lfo1", "noise1", "out1", "rig/@")))
        self.assertEqual(digest(s), before)
        self.fails(3, "adopt:main/rig/@", "send", "--adopt", "*")
        self.send("*")
        self.assertEqual(digest(s), before)
        self.settled()
        # The program goes on from there, and only what it changes changes.
        self.edit_file("src/main.tdl", ":const0value 3.0", ":const0value 4.0")
        self.assertEqual([(o["kind"], o["id"]) for o in self.sync()], [("SetParam", "main/rig/@/inner/@/k")])
        self.settled()
        self.assertEqual((s.op("rig/inner/k").par.const0value.val, s.op("rig").par.Speed.val, s.op("noise1").par.period.mode), (4.0, 3.0, PM.EXPORT))
        # Another import says the same again.
        self.imported()
        self.settled()

    def test_one_component_alone_and_the_rest_stays_with_its_maker(self):
        s = self.network()
        text, _ = self.imported("rig")
        self.assertIn('(external "noise1" td/noiseCHOP)', text)
        self.assertNotIn(":id \"lfo1\"", text)
        self.send("rig", tokens=["adopt:main/rig/@"])
        self.settled()
        marked = {n for n in ("lfo1", "noise1", "out1", "copy", "rig", "rig/amp", "rig/in1", "rig/inner/k") if s.op(n).storage.get("tdl_bridge")}
        self.assertEqual(marked, {"rig", "rig/amp", "rig/in1", "rig/inner/k"})
        self.assertEqual([w[0].name for w in s.op("rig")._row()], ["noise1"])

    def test_what_the_program_says_otherwise_is_a_visible_change_and_the_rest_stays(self):
        s = self.sandbox()
        a = s.create("constantCHOP", "a")
        a.par.const0value.val, a.par.const0name.val = 5.0, "beat"
        self.tdl("doctor")
        self.source('(let [a (td/constantCHOP :id "a" :const0value 3.0)] (outputs :a a))')
        p = self.plan("--adopt", "a")
        self.assertEqual([(o["kind"], o.get("field"), o.get("before"), o.get("after")) for o in p["operations"]], [("AdoptNode", None, None, None), ("SetParam", "const0value", 5.0, 3.0)])
        self.send("a", tokens=["adopt:main/a"])
        self.assertEqual((a.par.const0value.val, a.par.const0name.val), (3.0, "beat"))
        self.settled()

    def test_what_others_make_again_is_never_taken_over(self):
        s = self.sandbox()
        r, item, shader = s.create("replicatorCOMP", "r"), s.create("baseCOMP", "item1"), s.create("glslTOP", "x")
        item.__dict__["replicator"] = r
        self.assertEqual([o.name for o in shader.docked], ["x_pixel", "x_info"])
        clone = s.create("baseCOMP", "clone")
        clone.create("constantCHOP", "inside")
        clone.par.clone.val = "item1"
        loaded = s.create("baseCOMP", "loaded")
        loaded.create("constantCHOP", "inside")
        loaded.par.externaltox.val = "parts/x.tox"
        self.tdl("doctor")
        self.edit_file("tdl.toml", "[target.stage]", '[policy]\nlevel = "open"\n\n[target.stage]')
        text, report = self.imported("*")
        for n in ("item1", "x_pixel", "x_info", '"inside"'):
            self.assertNotIn(":id \"%s\"" % n.strip('"'), text)
        self.assertTrue([x for x in report if x.startswith("item1: ") and "makes it again" in x], report)
        p = self.send("*")
        self.assertNotIn("adopt:main/item1", p["approvals_missing"])
        self.assertIsNone(item.storage.get("tdl_bridge"))
        self.assertIsNone(clone.op("inside").storage.get("tdl_bridge"))
        self.settled()
        self.assertIn("makes it again", json.dumps(self.fails(3, "cannot be taken over", "plan", "--adopt", "item1")))

    def test_the_bridge_itself_refuses_what_is_not_the_planned_operator(self):
        s = self.sandbox()
        s.create("noiseCHOP", "a").par.amp.val = 5.0
        self.tdl("doctor")
        self.source('(let [a (td/noiseCHOP :id "a" :amp 5.0)] (outputs :a a))')
        self.plan("--adopt", "a", "--approve", "adopt:main/a")
        s.op("a").destroy()
        s.create("noiseCHOP", "a").par.amp.val = 5.0
        self.fails(3, "E7", *self.apply_args())
        self.assertIsNone(s.op("a").storage.get("tdl_bridge"))
        # One of another project stays with it.
        s.op("a").store("tdl_bridge", {"v": 1, "project": "other", "id": "main/a", "session": "x", "op": 1})
        s.op("a").tags = {"tdl:other"}
        self.plan("--adopt", "a", "--approve", "adopt:main/a")
        self.fails(3, "project other", *self.apply_args())

    def test_a_lost_record_is_no_reason_to_start_again(self):
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component [size (slider 1.0 0.0 2.0)] (td/mathCHOP :id "m" :inputs [a] :gain size))] (outputs :b box))')
        self.sync()
        a = self.op("a")
        a.par.const0value.val, self.op("box").par.Size.val, number = 7.0, 1.5, a.id
        shutil.rmtree(os.path.join(self.dir, ".tdl"))
        self.fails(3, "--adopt", "plan")
        p = self.plan("--adopt", "*")
        # The value that somebody set in between is shown before the program takes it back.
        self.assertEqual([(o["field"], o["before"], o["after"]) for o in p["operations"] if o["kind"] == "SetParam"], [("const0value", 7.0, 1.0)])
        self.write_file("src/main.tdl", self.read_file("src/main.tdl").replace("1.0) box", "7.0) box"))
        p = self.send("*")
        self.assertEqual({o["kind"] for o in p["operations"]}, {"AdoptNode"})
        self.settled()
        self.assertEqual((self.op("a").id, self.op("a").par.const0value.val, self.op("box").par.Size.val), (number, 7.0, 1.5))

    def test_a_taken_name_says_what_can_be_done(self):
        self.source('(let [a (td/constantCHOP :id "a")] (outputs :a a))')
        self.sync()
        self.op().create("mathCHOP", "b").par.gain.val = 2.0
        self.source('(let [a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a] :gain 2.0)] (outputs :b b))')
        c = self.fails(3, "name_taken", "plan")["conflicts"][0]
        self.assertIn("tdl plan --adopt b", c["help"])
        p = self.send("b", tokens=["adopt:main/b"])
        self.assertEqual([o["kind"] for o in p["operations"]], ["AdoptNode", "SetInput"])
        self.settled()
        # Another class is no candidate.
        self.op().create("noiseCHOP", "c")
        self.source('(let [a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a] :gain 2.0) c (td/lfoCHOP :id "c")] (outputs :b b :c c))')
        self.assertIn("wants a lfoCHOP", self.fails(3, "name_taken", "plan")["conflicts"][0]["help"])
        self.assertIn("it is a noiseCHOP", json.dumps(self.fails(3, "cannot be taken over", "plan", "--adopt", "c")))

    def test_an_operator_moved_by_hand_is_found_where_it_is_now(self):
        self.source('(let [a (td/constantCHOP :id "a") b (td/constantCHOP :id "b" :const0value 2.0) box (component (td/nullCHOP :id "n" :inputs [a]))] (outputs :b b :box box))')
        self.sync()
        b, box = self.op("b"), self.op("box")
        moved = box.create("constantCHOP", "b")
        moved.par.const0value.val, moved.storage, moved._tags = 9.0, json.loads(json.dumps(b.storage)), set(b._tags)
        b.destroy()
        notes = self.plan()["notes"]
        self.assertTrue([n for n in notes if "tdl plan --adopt box/b" in n], notes)
        # The program follows, and the operator with everything on it goes on.
        self.source('(let [a (td/constantCHOP :id "a") box (component (let [n (td/nullCHOP :id "n" :inputs [a]) b (td/constantCHOP :id "b" :const0value 9.0)] {:n n :b b}))] (outputs :box (get box :n)))')
        p = self.send("box/b", tokens=["adopt:main/box/@/b"])
        self.assertEqual([(o["kind"], o["id"]) for o in p["operations"]], [("AdoptNode", "main/box/@/b")])
        self.assertTrue(moved.valid and self.op("box/b").id == moved.id)
        self.settled()

    # ---- operators of a person between ours

    CHAIN = """(let [a (td/constantCHOP :id "a" :const0value %s) b (td/mathCHOP :id "b" :inputs [a])
      box (component (let [m (td/mathCHOP :id "m" :inputs [b]) n (td/nullCHOP :id "n" :inputs [m])] n)) out (td/nullCHOP :id "out" :inputs [box])] (outputs :o out))"""

    def between(self, first, last, name, up=None):
        x = (up or self.op()).create("lagCHOP", name)
        x.inputConnectors[0].connect(self.op(first).outputConnectors[0])
        self.op(last).inputConnectors[0].connect(x.outputConnectors[0])
        return x

    def test_an_operator_that_somebody_puts_between_ours_stays_there(self):
        self.source(self.CHAIN % "1.0")
        self.sync()
        mine, deep = self.between("box", "out", "mine"), self.between("box/m", "box/n", "deep", self.op("box"))
        source = lambda n: self.op(n)._row()[0][0].name  # noqa: E731
        for value in ("1.0", "2.0", "3.0"):
            self.source(self.CHAIN % value)
            notes = self.plan()["notes"]
            self.assertTrue([n for n in notes if "reads mine" in n] and [n for n in notes if "reads box/deep" in n], notes)
            self.sync()
            self.settled()
        self.assertEqual((source("out"), source("box/n"), self.op("a").par.const0value.val), ("mine", "deep", 3.0))
        # An import says that they are there and whose they are, and has nothing to send.
        text, report = self.imported()
        self.assertIn('(external "mine" td/lagCHOP)', text)
        self.assertIn('(external "box/deep" td/lagCHOP)', text, report)
        self.settled()
        self.assertEqual((source("out"), source("box/n")), ("mine", "deep"))
        # What they read cannot go while they read it.
        self.source('(let [a (td/constantCHOP :id "a" :const0value 3.0)] (outputs :a a))')
        self.fails(3, "", "plan")
        self.assertTrue(mine.valid and deep.valid)

    def test_a_wire_from_an_operator_that_is_gone_gives_way_to_the_program(self):
        self.source(self.CHAIN % "1.0")
        self.sync()
        self.between("box", "out", "mine")
        self.ok("sync", "pull")
        # Somebody opens the project without the changes: all of it is made again, and there is no `mine`.
        self.op().destroy()
        p = self.plan()
        self.assertTrue([n for n in p["notes"] if "mine by hand" in n], p["notes"])
        self.sync()
        self.settled()
        self.assertEqual(self.op("out")._row()[0][0].name, "box")

    def test_a_loop_through_an_operator_of_a_person_is_found(self):
        self.source('(let [s (td/constantCHOP :id "s") a (td/mathCHOP :id "a" :inputs [s]) b (td/mathCHOP :id "b" :inputs [a]) c (td/mathCHOP :id "c" :inputs [s])] (outputs :b b :c c))')
        self.sync()
        self.between("b", "c", "mine")
        self.ok("plan")
        self.source('(let [s (td/constantCHOP :id "s") c (td/mathCHOP :id "c" :inputs [s]) a (td/mathCHOP :id "a" :inputs [c]) b (td/mathCHOP :id "b" :inputs [a])] (outputs :b b))')
        c = self.fails(3, "invalid_result", "plan")["conflicts"][0]
        self.assertIn("cycle", json.dumps(c["source"]))
        self.assertIn("tdl sync release main/c", c["help"])

    BACK = '(let [a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a] :gain (channel (external "mine" CHOP) 0))] (outputs :b b))'

    def test_a_loop_through_a_parameter_of_a_person_is_found(self):
        self.source('(let [a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a])] (outputs :b b))')
        self.sync()
        mine = self.op().create("lagCHOP", "mine")
        mine.par.lag1.expr = "op('b')[0]"
        self.ok("plan")
        self.source(self.BACK)
        c = self.fails(3, "invalid_result", "plan")["conflicts"][0]
        self.assertIn("main/b.gain", c["source"])
        self.assertIn("external:mine.lag1", c["source"])
        self.assertIn("does not manage mine", c["help"])
        # Another parameter of ours, or a frame later, is no loop. Code that nobody here understands is said and stops nothing.
        for text, said in (("op('b').par.postoff", False), ("op('b')[0] * 2", True), ("op('b' + '')[0]", True)):
            mine.par.lag1.expr = text
            notes = [n for n in self.plan()["notes"] if "cannot be excluded" in n]
            self.assertEqual(bool(notes), said, (text, notes))
        self.sync()
        self.assertEqual((mine.par.lag1.expr, mine.name), ("op('b' + '')[0]", "mine"))

    def test_a_use_deep_inside_a_component_of_a_person_is_said(self):
        self.source('(let [a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a])] (outputs :b b))')
        self.sync()
        box = self.op().create("baseCOMP", "theirs")
        out, deep = box.create("outCHOP", "out1"), box.create("constantCHOP", "deep")
        out.inputConnectors[0].connect(deep.outputConnectors[0])
        self.op("b").inputConnectors[0].connect(box.outputConnectors[0])
        self.assertFalse([n for n in self.plan()["notes"] if "cannot be excluded" in n])
        deep.par.const0value.expr = "op('../b')[0]"
        notes = [n for n in self.plan()["notes"] if "cannot be excluded" in n]
        self.assertTrue(notes and "external:theirs.contents" in notes[0], notes)
        self.sync()
        self.assertTrue(box.valid and deep.valid)

    def test_a_loop_that_only_people_made_stops_nothing(self):
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/mathCHOP :id "b" :inputs [a])] (outputs :b b))')
        self.sync()
        x, y = self.op().create("mathCHOP", "x"), self.op().create("mathCHOP", "y")
        x.inputConnectors[0].connect(y.outputConnectors[0])
        y.inputConnectors[0].connect(x.outputConnectors[0])
        self.source('(let [a (td/constantCHOP :id "a" :const0value 2.0) b (td/mathCHOP :id "b" :inputs [a])] (outputs :b b))')
        self.sync()
        self.assertEqual(self.op("a").par.const0value.val, 2.0)
        self.assertEqual((x._row()[0][0], y._row()[0][0]), (y, x))

    # ---- identities

    NAMED = """(module stage)
(define-syntax band (syntax-rules () ((_ in g) (let [filter (td/mathCHOP :inputs [in] :gain g) smooth (td/lagCHOP :inputs [filter])] smooth))))
(defn twice [[x CHOP]] CHOP (let [once (td/mathCHOP :inputs [x] :gain 2.0)] once))
(defpatch main []
  (let [src (td/constantCHOP :id "src" :const0value 0.5)
        low (band src 0.5)
        high (band src 1.5)
        more (twice low)
        deck (component (let [again (twice high)] again))
        level (+ (* 2.0 (channel src 0)) 1.0)
        all (for [i (range 3) :key i] (td/constantCHOP :const0value (f32 i)))
        out (td/constantCHOP :id "out" :const0value level)]
    (outputs :out out :more more :deck deck :a (at all 0) :b (at all 1) :c (at all 2))))"""

    def test_an_import_keeps_the_identities_of_everything_that_was_generated(self):
        self.write_file("src/main.tdl", self.NAMED)
        for level in ("O0", "O1"):
            with self.subTest(level):
                self.op() and self.op().destroy()
                shutil.rmtree(os.path.join(self.dir, ".tdl"), True)
                self.write_file("src/main.tdl", self.NAMED)
                self.ok("--opt-level", level, "send")
                marks = lambda: {o.path: o.storage["tdl_bridge"]["id"] for o in td.everything() if o.storage.get("tdl_bridge", {}).get("id")}  # noqa: E731
                before = marks()
                self.assertIn("main/high/filter", before.values())
                text, _ = self.imported()
                self.assertIn(':id "/high/filter"', text)
                self.assertEqual(self.ok("--opt-level", level, "plan", "--out", self.change)["operations"], [])
                self.assertEqual(marks(), before)

    def test_a_name_given_by_hand_becomes_source_and_the_identity_stays(self):
        self.source(self.CHAIN % "1.0")
        self.sync()
        self.op("b").name, self.op("box").name, number = "gain_stage", "deck", self.op("b").id
        self.settled()
        text, _ = self.imported()
        self.assertIn(':id "b" :named "gain_stage"', text)
        self.assertIn(':id "box" :named "deck"', text)
        self.settled()
        # From another folder without any record it is the same network as well.
        shutil.rmtree(os.path.join(self.dir, ".tdl"))
        shutil.rmtree(os.path.join(self.dir, "overrides"), True)
        self.assertEqual({o["kind"] for o in self.plan("--adopt", "*")["operations"]}, {"AdoptNode"})
        self.send("*")
        self.assertEqual((self.op("gain_stage").id, self.op("deck").name), (number, "deck"))
        self.settled()
        # The program can name it in another way without making another operator.
        self.edit_file("src/main.tdl", ':named "gain_stage"', ':named "gain2"')
        self.assertEqual([o["kind"] for o in self.sync()], ["RenameNode"])
        self.assertEqual(self.op("gain2").id, number)
        self.settled()


if __name__ == "__main__":
    unittest.main()
