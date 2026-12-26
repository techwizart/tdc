"""Components that go out, are changed by hand, come back as a program and are recovered. The host is the stand-in, the program and the bridge are real."""
import json
import os
import unittest

import fake_td
from rig import SANDBOX, Rig, approving, td

DECK = """  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        base (td/nullCOMP :id "base")
        deck (component :class containerCOMP :w 320 [speed (slider 0.5 0.0 2.0)]
               (let [own (td/nullCHOP :id "own" :inputs [clock])
                     k (td/constantCHOP :id "k" :const0value speed)
                     MORE
                     inner (component (let [knee (td/mathCHOP :id "knee" :inputs [own k] :gain GAIN)
                                            joint (td/nullCOMP :id "joint" :parentxformsrc "specify" :parentobject (ref base))] {:knee knee}))]
                 {:knee (get inner :knee) :own own}))
        out (td/nullCHOP :id "out" :inputs [(get deck :knee)])]
    (outputs :v out))"""


class RoundTrip(Rig):
    def deck(self, gain="2.0", more="", text=DECK):
        self.source(text.replace("GAIN", gain).replace("MORE", more))

    def yes(self, *more):
        """Sends with every approval that the plan asks for."""
        p = self.plan(*more)
        return self.sync(*approving(p["approvals_missing"]), *more)

    def handles(self):
        found, stack = {}, list(self.inside())
        while stack:
            o = stack.pop()
            found[o.path[len(SANDBOX) + 1:]] = o.id
            stack.extend(o.children)
        return found

    def places(self):
        return {n: (self.op(n).nodeX, self.op(n).nodeY) for n in self.handles()}

    def imported(self, *more):
        """The network as a program, in the place of the source."""
        live, out = os.path.join(self.tmp, "live.json"), os.path.join(self.tmp, "imported")
        self.ok("snapshot", "--out", live)
        v = self.ok("import", live, "--out", out, "--replace", *more)
        with open(v["source"], encoding="utf-8") as f:
            text = f.read()
        self.write_file("src/main.tdl", text)
        return text, v["report"]

    def test_an_expression_that_touchdesigner_starts_with_is_no_edit(self):
        body = '(let [k (td/constantCHOP :id "k" :const0value 1.0%s)] (outputs :k k))'
        self.source(body % "")
        self.sync()
        usual, p = fake_td.ParMode.EXPRESSION, self.op("k").par.rate
        p.__dict__.update(defaultMode=usual, defaultExpr="me.time.rate", _mode=usual, _expr="me.time.rate")
        text, _ = self.imported()
        self.assertNotIn(":rate", text)
        self.assertEqual(self.ok("plan", "--out", self.change)["operations"], [])
        # Another one is an edit, and the program can take the parameter.
        p.expr = "me.time.rate / 2"
        self.assertIn(":rate", self.imported()[0])
        p.expr = "me.time.rate"
        self.source(body % " :rate 30.0")
        self.sync()
        self.assertEqual((p.mode, p.val), (fake_td.ParMode.CONSTANT, 30.0))
        self.settled()
        # Without it the operator goes back to the expression, which is its default.
        self.source(body % "")
        self.assertEqual([(o["field"], o["mode"]) for o in self.sync()], [("rate", "default")])
        self.assertEqual((p.mode, p.expr), (usual, "me.time.rate"))
        self.settled()

    def test_the_imported_program_is_the_same_network(self):
        self.deck()
        self.sync()
        before, places, writes = self.handles(), self.places(), self.writes()
        text, report = self.imported()
        self.assertIn('(component :id "deck" :class containerCOMP', text)
        self.assertIn("[speed (slider 0.5 0.0 2.0)]", text)
        self.assertNotIn("identity", json.dumps([r for r in report if "main" in r]))
        # Every operator has the identity that it had, so nothing is made, wired, reset or placed again.
        for level in ("O0", "O1"):
            self.assertEqual(self.ok("--opt-level", level, "plan", "--out", self.change)["operations"], [], level)
        self.assertEqual((self.handles(), self.places(), self.writes()), (before, places, writes))
        # The program goes on from there.
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 4.0")
        self.assertEqual([(o["kind"], o["id"]) for o in self.sync()], [("SetParam", "main/deck/@/inner/@/knee")])
        self.assertEqual(self.handles(), before)
        self.settled()

    VOICES = """(defn voice [] component
  (component [gain (slider 1.0 0.0 2.0) points (sequence 2 [pos (xy 0.0 0.0) weight (slider 1.0 0.0 2.0)])]
    (td/constantCHOP :id "level" :const0value gain :const1value (get (get (at points 1) :pos) :y))))
(defpatch main []
  (let [src (td/constantCHOP :id "src")
        a (voice)
        b (with (voice) :gain (channel src 0) :points [{:weight 0.5} {} {:pos [1.0 2.0]}])
        c (with (voice) :gain (bind (param (ref a) :Gain)))
        d (td/baseCOMP :id "d" :clone (ref a) :gain 1.5)
        desk (component [main-gain (slider 0.5 0.0 1.0)] (let [left (with (voice) :gain main-gain)] left))]
    (outputs :a a :b b :c c :d d :desk desk)))"""

    def test_interfaces_come_back_with_what_drives_them(self):
        self.write_file("src/main.tdl", "(module stage)\n" + self.VOICES)
        self.sync()
        self.settled()
        # A person plays with one, adds a block, and changes a value that the program set.
        self.op("a").par.Gain.val, self.op("a").seq.Points.numBlocks = 0.75, 3
        self.op("d").par.Gain.val = 0.25
        text, report = self.imported()
        self.assertNotIn("(keep-observed)", text, report)
        for part in ("(ref src)", "gain main-gain", "(bind (param (ref a) :Gain))", ":clone (ref a)", ":Points2posy 2.0", "0.25", "(sequence 2 ["):
            self.assertIn(part.lower(), text.lower())
        for level in ("O0", "O1"):
            self.assertEqual(self.ok("--opt-level", level, "plan", "--out", self.change)["operations"], [], level)
        self.assertEqual((self.op("a").par.Gain.val, self.op("a").seq.Points.numBlocks, self.op("d").par.Gain.val), (0.75, 3, 0.25))

    BENDS = """(let [hip (td/boneCOMP :id "hip" :tx (opaque :expression "op('at')['tx']"))
      knee (td/boneCOMP :id "knee" :under (ref hip) :ry 5.0)
      at (td/objectCHOP :id "at" :target (ref knee))]
  (outputs :o at))"""

    def above(self, name):
        up = self.op(name)._above
        return None if up is None else up.name

    def test_a_component_above_that_no_program_can_say_survives_an_import(self):
        self.source(self.BENDS)
        self.yes()
        self.assertEqual(self.above("knee"), "hip")
        text, report = self.imported()
        self.assertIn(":under (keep-observed)", text)
        # A document of the whole network would say that nothing is above it.
        self.fails(1, "TDXN has no form for it", "build", "--emit", "tdxn")
        self.assertTrue([r for r in report if r.startswith("knee.@under") and "(keep-observed) in the source" in r], report)
        # Import, compile and plan: nothing to do, and nothing that anybody has to approve.
        for level in ("O0", "O1"):
            p = self.ok("--opt-level", level, "plan", "--out", self.change)
            self.assertEqual((p["operations"], p["approvals_missing"]), ([], []), level)
        # The program goes on without a word about the wire.
        self.edit_file("src/main.tdl", ":ry 5.0", ":ry 6.0")
        # A bone keeps state, so every change of it asks. This one is about the angle alone.
        self.assertEqual([(o["id"], o["field"]) for o in self.yes()], [("main/knee", "ry")])
        self.edit_file("src/main.tdl", " :under (keep-observed)", "")
        self.assertEqual(self.ok("plan", "--out", self.change)["operations"], [])
        self.assertEqual(self.above("knee"), "hip")
        self.settled()

    def test_a_component_above_goes_only_when_the_program_takes_it_away(self):
        self.source(self.BENDS)
        self.yes()
        self.source(self.BENDS.replace(" :under (ref hip)", ""))
        p = self.plan()
        self.assertEqual([(o["id"], o["field"], o["mode"]) for o in p["operations"]], [("main/knee", "@under", "default")])
        # The plan says what goes and how to keep it, and asks first.
        self.assertTrue([n for n in p["notes"] if n.startswith("main/knee leaves") and ":under (keep-observed)" in n], p["notes"])
        self.assertEqual(p["approvals_missing"], ["state:main/knee"])
        self.fails(3, "state:main/knee", *self.apply_args())
        self.assertEqual(self.above("knee"), "hip")
        self.yes()
        self.assertIsNone(self.above("knee"))
        self.settled()

    def test_an_imported_program_takes_back_only_what_it_sets(self):
        self.deck()
        self.sync()
        knee = self.op("deck/inner/knee")
        knee.par.postoff.val, knee.par.align.val = 4.0, "start"
        text, _ = self.imported()
        self.assertIn(":postoff 4.0", text)
        self.edit_file("src/main.tdl", ':align "start"', ":align (keep-observed)")
        self.sync()
        self.settled()
        # From here on the program had set the one and not the other.
        self.edit_file("src/main.tdl", " :postoff 4.0", "")
        self.edit_file("src/main.tdl", " :align (keep-observed)", "")
        self.assertEqual([(o["id"], o["field"], o["mode"]) for o in self.sync()], [("main/deck/@/inner/@/knee", "postoff", "default")])
        self.assertEqual((knee.par.postoff.val, knee.par.align.val, knee.par.gain.val), (0.0, "start", 2.0))
        self.settled()

    def test_work_of_a_person_in_a_component_comes_along(self):
        self.deck()
        self.sync()
        mine = self.op("deck/inner").create("mathCHOP", "mine")
        mine.inputConnectors[0].connect(self.op("deck/inner/knee").outputConnectors[0])
        mine.par.gain.val = 0.25
        # It belongs to the person until they hand it over, so the source leaves it out and the next plan has nothing to do.
        text, report = self.imported()
        self.assertNotIn('"mine"', text)
        self.assertTrue(any(r.startswith("deck/inner/mine: not managed") for r in report), report)
        self.settled()
        live, out = os.path.join(self.tmp, "live.json"), os.path.join(self.tmp, "handed")
        self.ok("snapshot", "--adopt", "deck/inner/mine", "--out", live)
        with open(self.ok("import", live, "--out", out)["source"], encoding="utf-8") as f:
            text = f.read()
        self.assertIn('(td/mathCHOP :id "mine" :inputs [knee] :gain 0.25)', text)
        self.write_file("src/main.tdl", text)
        p = self.plan("--adopt", "deck/inner/mine")
        self.assertEqual([(o["kind"], o["name"]) for o in p["operations"]], [("AdoptNode", "deck/inner/mine")])
        self.ok("send", "--adopt", "deck/inner/mine", *approving(p["approvals_missing"]))
        self.settled()
        self.assertEqual((mine.par.gain.val, mine.valid), (0.25, True))

    def test_a_new_reader_leaves_the_other_wires_alone(self):
        self.deck()
        self.sync()
        before = self.handles()
        self.assertEqual([w[0].name for w in self.op("deck")._row()], ["clock"])
        # `extra` is read first in the component, yet the wire of `clock` stays at the first connector.
        text = DECK.replace("base (td/nullCOMP", 'extra (td/constantCHOP :id "extra" :const0value 3.0)\n        base (td/nullCOMP', 1)
        text = text.replace('own (td/nullCHOP :id "own"', 'first (td/nullCHOP :id "first" :inputs [extra])\n                     own (td/nullCHOP :id "own"')
        self.deck(text=text)
        ops = self.sync()
        self.assertEqual([o["slot"] for o in ops if o["kind"] == "SetInput" and o["id"] == "main/deck/@"], [1])
        self.assertEqual([o for o in ops if o["kind"] == "SetParam"], [])
        self.assertEqual([w[0].name for w in self.op("deck")._row()], ["clock", "extra"])
        self.assertEqual((self.op("out")._value(), self.op("deck/first")._value()), (1.0, 3.0))
        self.assertEqual({n: h for n, h in self.handles().items() if n in before}, before)
        self.settled()

    def test_a_component_renamed_by_hand_stays_the_same_component(self):
        for follow in (True, False):
            with self.subTest(touchdesigner_updates_references=follow):
                td.follow_renames = follow
                self.deck()
                self.yes()
                before = {i for i in self.handles().values()}
                self.op("deck").par.Speed.val = 1.25
                self.op("deck").name = "desk"
                p = self.plan()
                self.assertTrue(all(o["kind"] == "SetParam" for o in p["operations"]), p["operations"])
                self.sync()
                self.settled()
                # The program changes, and what is new goes where the component is now.
                self.deck("3.0", 'n (td/nullCHOP :id "n" :inputs [k])')
                self.sync()
                self.assertEqual((self.op("desk/inner/knee").par.gain.val, self.op("desk/n").OPType), (3.0, "nullCHOP"))
                self.assertEqual(self.op("desk").par.Speed.val, 1.25)
                self.assertTrue(before <= set(self.handles().values()))
                self.settled()
                # A name back in the program alone cannot rename a full component; the message says what to do.
                self.ok("sync", "release", "main/deck/@", "name")
                self.fails(3, "rename the component back", "plan")
                self.op("desk").name = "deck"
                # What is inside reads the component as its parent, whatever its name is.
                self.assertEqual(self.sync(), [])
                self.settled()

    def test_a_component_that_moves_in_the_program_is_made_again_with_a_yes(self):
        self.deck()
        self.sync()
        before = self.handles()
        moved = DECK.replace("inner (component", 'inner (component :id "core"')
        self.deck(text=moved)
        p = self.plan()
        self.assertTrue(any(a.startswith("delete:main/deck/@/inner") for a in p["approvals_missing"]), p)
        self.fails(3, "approv", *self.apply_args())
        self.assertEqual(self.handles(), before)
        self.yes()
        after = self.handles()
        self.assertEqual({n: after[n] for n in ("clock", "base", "deck", "deck/own", "deck/k", "out")}, {n: before[n] for n in ("clock", "base", "deck", "deck/own", "deck/k", "out")})
        self.assertNotIn("deck/inner", after)
        self.assertEqual(self.op("out")._value(), 1.0)
        self.settled()

    def test_a_lost_reply_about_a_component_is_recovered(self):
        self.deck()
        self.plan()
        _, repair = self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        repair()
        before = self.handles()
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.settled()
        self.assertEqual(self.handles(), before)

    def test_a_failure_inside_a_component_loses_nothing_that_stood_there(self):
        self.deck()
        self.sync()
        before = self.handles()
        self.deck("3.0", 'n (td/mathCHOP :id "n" :inputs [k] :gain 7.0)')
        self.plan()
        td.hooks["normalize"] = lambda p, v: 9.0 if p.name == "gain" and v == 3.0 else v
        self.fails(5, "E721", *self.apply_args())
        td.hooks.clear()
        after = self.handles()
        self.assertEqual({n: h for n, h in after.items() if n in before}, before)
        # What the stopped request made is known and used again. The odd value may be somebody's, so it is a question.
        self.fails(3, "main/deck/@/inner/@/knee#par.gain", "plan")
        self.sync("--decide", "main/deck/@/inner/@/knee#par.gain=source")
        self.settled()
        self.assertEqual(self.handles(), after)
        self.assertEqual((self.op("deck/n").par.gain.val, self.op("deck/inner/knee").par.gain.val), (7.0, 3.0))

    def test_a_first_request_that_stops_goes_on(self):
        self.deck()
        self.plan()

        def refuse(p, v):
            if p.name == "gain":
                raise RuntimeError("not now")
            return v

        td.hooks["normalize"] = refuse
        self.fails(5, "E721", *self.apply_args())
        td.hooks.clear()
        made = self.handles()
        self.assertIn("deck/inner/knee", made)
        self.assertEqual(self.op("out").inputConnectors[0].connections, [])
        # Meanwhile somebody uses what is there. That is an edit like any other and is not overwritten.
        self.op("deck").par.w.val = 777
        p = self.plan()
        self.assertTrue(any("stopped in the middle" in n for n in p["notes"]), p["notes"])
        self.assertEqual([o for o in p["operations"] if o["kind"] in ("CreateNode", "DeleteNode")], [])
        self.yes()
        self.settled()
        self.assertEqual(self.handles(), made)
        self.assertEqual((self.op("out")._value(), self.op("deck").par.w.val), (1.0, 777))
        self.assertIn("par.w", self.ok("status")["base"]["overrides"]["fields"]["main/deck/@"])

    def test_a_document_carries_components(self):
        self.source("""  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        box (component (let [own (td/mathCHOP :id "own" :inputs [clock] :gain 2.0)] {:own own}))
        out (td/nullCHOP :id "out" :inputs [(get box :own)])]
    (outputs :v out))""")
        doc = os.path.join(self.tmp, "net.tdxn")
        self.ok("build", "--emit", "tdxn", "--out", doc)
        self.assertEqual(self.ok("plan", "--against", doc)["operations"], [])
        v = self.ok("import", doc, "--out", os.path.join(self.tmp, "doc"))
        with open(v["source"], encoding="utf-8") as f:
            self.assertIn('(component :id "box"', f.read())


if __name__ == "__main__":
    unittest.main()
