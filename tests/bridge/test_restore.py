"""Operators and components that a person deleted, and how they come back with what the deletion took, all the way through the bridge."""
import json
import unittest

from rig import Rig, fake_td, td

BOX = """(let [; Sound. The first part.
      a (td/constantCHOP :id "a" :const0value 0.5)
      ; Box. The second part.
      box (component (let [; Outer. What stands in it.
                           w (td/mathCHOP :id "w" :inputs [a])
                           ; Inner. A component in a component.
                           inner (component (let [; Deep. The last one.
                                                  v (td/mathCHOP :id "v" :inputs [w] :gain 3.0)%s] v))
                           ] inner))
      out (td/nullCHOP :id "out" :inputs [box])]
  (outputs :v out))"""
READERS = """(let [one (td/constantCHOP :id "one" :const0name "a" :const0value 0.4)
      two (td/constantCHOP :id "two" :const0name "b" :const0value 0.6)
      cam (td/cameraCOMP :id "cam") spare (td/cameraCOMP :id "spare")
      arm (td/nullCOMP :id "arm")
      info (td/infoCHOP :id "info" :op (ref one))
      sel (td/selectCHOP :id "sel" :chops [(ref one) (ref two)])
      all (td/mergeCHOP :id "all" :inputs [one two])
      late (td/mathCHOP :id "late" :inputs [one] :gain (channel one 0))
      push (td/mathCHOP :id "push" :inputs [two] :gain (export (channel one "a")))
      eye (td/lightCOMP :id "eye" :under (ref arm))
      view (td/renderTOP :id "view" :camera [(ref cam) (ref spare)] :lights (ref eye))]
  (outputs :i info :s sel :all all :l late :p push :v view))"""


class Deleted(Rig):
    def shape(self):
        """Everything in the network that a deletion can touch."""
        self.ok("snapshot", "--out", self.tmp + "/now.json")
        with open(self.tmp + "/now.json", encoding="utf-8") as f:
            return {o["name"]: (o["class"], o["inputs"], o["params"]) for o in json.load(f)["objects"]}

    def delete(self, *names):
        for name in names:
            self.op(name).destroy()

    def back(self, *ids):
        for i in ids:
            self.ok("sync", "resolve", i, "source")

    def notes(self, words="deleted by hand"):
        return [n for n in self.plan()["notes"] if words in n]

    def tombstones(self):
        return self.ok("status")["base"]["overrides"]["tombstones"]

    def clean(self):
        """Nothing is left to do, and nothing remembers the deletion."""
        self.settled()
        self.assertEqual(self.ok("status")["base"]["overrides"], {"fields": {}, "tombstones": []})
        self.assertEqual(self.notes(), [])

    def test_a_component_comes_back_with_all_that_was_in_it(self):
        self.source(BOX % "")
        self.sync()
        want = self.shape()
        self.assertIn("box/inner/v", want)
        for sent in (True, False):
            with self.subTest(sent_in_between=sent):
                self.delete("box")
                if sent:
                    self.sync()
                    self.assertEqual(len(self.notes()), 1, "one line for all of it, as long as it is deleted")
                    self.assertIn("main/box/@ was deleted by hand with everything in it", self.notes()[0])
                    v = self.fails(1, "main/box/@/inner/@/v", "verify", "out")
                    self.assertEqual((v["network_is_the_program"], v["ok"]), (False, False))
                self.back("main/box/@")
                self.sync()
                self.assertEqual(self.shape(), want)
                self.clean()
                self.assertTrue(self.ok("verify", "out")["network_is_the_program"])

    def test_a_part_of_a_component_comes_back_alone(self):
        self.source(BOX % "")
        self.sync()
        want = self.shape()
        self.delete("box/inner")
        self.sync()
        # The connector of the box lost its wire, and `send` arranges what is there.
        self.ok("layout")
        self.assertIn("main/box/@/inner/@", self.notes()[0])
        self.back("main/box/@/inner/@")
        self.sync()
        self.assertEqual(self.shape(), want)
        self.clean()
        # Without the box around it nothing has a place.
        self.delete("box")
        self.sync()
        self.back("main/box/@/inner/@")
        self.assertIn("has no place without main/box/@", json.dumps(self.plan()["notes"]))
        self.assertEqual(self.sync(), [])
        # A decision of its own keeps a part deleted.
        self.back("main/box/@")
        self.ok("sync", "resolve", "main/box/@/inner/@", "live")
        self.sync()
        self.assertIsNotNone(self.op("box/w"))
        self.assertIsNone(self.op("box/inner"))
        self.settled()
        # The box is there, and saying it again brings the rest.
        self.back("main/box/@")
        self.sync()
        self.assertEqual(self.shape(), want)
        self.clean()

    def test_the_operator_at_a_border_comes_back_with_the_wires_on_both_sides(self):
        self.source(BOX % "")
        self.sync()
        want = self.shape()
        for name in [n for n in want if n.startswith("box/") and n.rsplit("/", 1)[1].startswith(("in_", "out_"))]:
            with self.subTest(name):
                logical = next(i for i in self.ids() if self.ids()[i] == name)
                self.delete(name)
                self.sync()
                self.back(logical)
                self.sync()
                self.assertEqual(self.shape(), want)
                self.clean()

    def ids(self):
        self.ok("snapshot", "--out", self.tmp + "/ids.json")
        with open(self.tmp + "/ids.json", encoding="utf-8") as f:
            return {o["logical_id"]: o["name"] for o in json.load(f)["objects"] if o.get("logical_id")}

    def test_every_use_of_an_operator_comes_back_with_it(self):
        self.source(READERS)
        self.sync()
        want = self.shape()
        for forget in (None, True):
            for sent in (True, False):
                for apart in (True, False):
                    with self.subTest(texts_go=forget, sent_in_between=sent, one_by_one=apart):
                        td.hooks["forget"] = forget
                        self.delete("one", "two", "cam", "arm")
                        if sent:
                            self.sync()
                        for i in ("one", "cam", "two", "arm"):
                            self.back("main/" + i)
                            if apart:
                                self.approve_all()
                                self.settled()
                        self.approve_all()
                        self.assertEqual(self.shape(), want)
                        self.clean()

    def test_a_chain_comes_back_in_any_order(self):
        self.source('(let [a (td/constantCHOP :id "a") %s] (outputs :v d))' % " ".join('%s (td/mathCHOP :id "%s" :inputs [%s])' % x for x in (("b", "b", "a"), ("c", "c", "b"), ("d", "d", "c"))))
        self.sync()
        want = self.shape()
        for order in ("abc", "cba", "bac"):
            with self.subTest(order):
                self.delete(*order)
                self.sync()
                for name in order:
                    self.back("main/" + name)
                    self.sync()
                    self.settled()
                self.assertEqual(self.shape(), want)
                self.clean()

    def test_what_a_person_did_otherwise_stays(self):
        self.source('(let [a (td/constantCHOP :id "a") b (td/constantCHOP :id "b") x (td/mathCHOP :id "x" :inputs [a] :gain 2.0) y (td/mathCHOP :id "y" :inputs [a])] (outputs :x x :y y :b b))')
        self.sync()
        self.delete("a")
        self.op("x").inputConnectors[0].connect(self.op("b").outputConnectors[0])
        self.op("x").par.gain.val = 7.0
        self.sync()
        self.back("main/a")
        self.assertIn("tdl sync release main/x in.0", self.notes("main/x#in.0 was changed by hand too")[0])
        self.sync()
        self.assertEqual(([w[0].name for w in self.op("x")._wires], self.op("x").par.gain.val, [w[0].name for w in self.op("y")._wires]), (["b"], 7.0, ["a"]))
        self.settled()
        self.ok("sync", "release", "main/x", "in.0")
        self.sync()
        self.assertEqual([w[0].name for w in self.op("x")._wires], ["a"])

    def test_a_program_that_changes_a_deleted_component_asks_about_it(self):
        self.source(BOX % "")
        self.sync()
        self.delete("box")
        self.sync()
        self.source(BOX % ' u (td/mathCHOP :id "u" :inputs [v])')
        v = self.fails(3, "main/box/@", "plan")
        self.assertEqual([(c["address"], c["reason"], c["choices"]) for c in v["conflicts"]], [("main/box/@", "delete_edit", ["source", "live"])])
        self.ok("sync", "resolve", "main/box/@", "live")
        self.sync()
        self.settled()
        self.assertIsNone(self.op("box"))
        self.assertIn("main/box/@/inner/@/u", self.tombstones())
        self.back("main/box/@")
        self.sync()
        self.assertIsNotNone(self.op("box/inner/u"))
        self.clean()

    def test_a_name_that_somebody_else_took_is_said(self):
        self.source(BOX % "")
        self.sync()
        self.delete("a")
        self.sync()
        mine = self.op().create("noiseCHOP", "a")
        self.back("main/a")
        self.fails(3, "that no program manages has the name a there", "send")
        mine.name = "mine"
        self.sync()
        self.clean()
        self.assertTrue(mine._valid)

    def test_a_program_that_reads_a_deleted_operator_says_how_it_comes_back(self):
        text = '(let [a (td/constantCHOP :id "a") b (td/constantCHOP :id "b") x (td/mathCHOP :id "x" :inputs [%s])] (outputs :x x :a a :b b))'
        self.source(text % "b")
        self.sync()
        self.delete("a")
        self.sync()
        self.source(text % "a")
        self.fails(3, "tdl sync resolve main/a source", "send")
        self.back("main/a")
        self.sync()
        self.clean()

    def test_a_stop_in_the_middle_loses_nothing(self):
        self.source(BOX % "")
        self.sync()
        want = self.shape()
        self.delete("box", "a")
        self.sync()
        self.back("main/box/@", "main/a")
        # TouchDesigner refuses one step, and what was made before it stays.
        real, left = fake_td.OP.create, [4]

        def create(o, *a, **k):
            left[0] -= 1
            if left[0] < 0:
                raise td.tdError("no more")
            return real(o, *a, **k)

        fake_td.OP.create = create
        try:
            self.assertNotEqual(self.tdl("send")[0], 0)
        finally:
            fake_td.OP.create = real
        self.sync()
        self.assertEqual(self.shape(), want)
        self.clean()

    def test_it_comes_back_after_reopening_and_with_the_optimizer(self):
        self.write_file("src/main.tdl", "(module stage)\n(defpatch main [[x (Signal F32)] [y (Signal F32)]]\n (let [a (* x 2.0) b (* x 2.0) p (* a y) q (+ b y)] (outputs :p p :q q)))\n")
        settings = self.read_file("tdl.toml")
        self.assertNotIn("[optimization]", settings)
        for level in ("O0", "O1"):
            with self.subTest(level):
                self.write_file("tdl.toml", settings + '\n[optimization]\nlevel = "%s"\n' % level)
                self.approve_all()
                want = self.shape()
                self.delete(next(o.name for o in self.inside() if self.op(o.name)._wires))
                self.sync()
                td.reopen()
                session = self.session()
                self.ok("sync", "adopt", "--confirm-session", session)
                self.back(*self.tombstones())
                self.sync()
                self.assertEqual(self.shape(), want)
                self.assertEqual(self.plan()["operations"], [])
                self.assertEqual(self.tombstones(), [])

    def session(self):
        self.ok("snapshot", "--out", self.tmp + "/s.json")
        with open(self.tmp + "/s.json", encoding="utf-8") as f:
            return json.load(f)["session"]

    def test_what_a_person_pinned_stays(self):
        self.source('(let [arm (td/nullCOMP :id "arm") eye (td/lightCOMP :id "eye" :under (ref arm))] (outputs :e eye))')
        self.sync()
        self.delete("arm")
        self.sync()
        self.ok("sync", "pin", "main/eye", "@under")
        self.back("main/arm")
        self.sync()
        self.assertIsNone(self.op("eye")._above)
        self.settled()

    def test_notes_of_the_layout_follow_what_is_there(self):
        self.source(BOX % "")
        self.sync()
        self.op("box").name = "deck"
        self.source((BOX % "").replace(":gain 3.0", ':gain 4.0').replace("(outputs", '(outputs :b (td/nullCHOP :id "more" :inputs [a])'))
        self.sync()
        self.assertEqual(self.ok("layout")["not_there"], 0)
        self.delete("deck/inner")
        self.source((BOX % "").replace("(outputs", '(outputs :b (td/nullCHOP :id "more" :inputs [a]) :c (td/nullCHOP :id "third" :inputs [a])').replace(":gain 3.0", ":gain 4.0"))
        self.sync()
        self.assertGreater(self.ok("layout")["not_there"], 0)


if __name__ == "__main__":
    unittest.main()
