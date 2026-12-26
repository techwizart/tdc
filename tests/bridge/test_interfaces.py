"""Components as reusable parts: controls that the program sets from outside, instances, clones, sequences and Python parameters."""
import unittest

from rig import Rig, approving, fake_td  # isort: skip

VOICE = """(defn voice [] component
  (component [gain (slider 1.0 0.0 2.0) look (choice "add" ["add" "sub"] :labels ["Add" "Subtract"])] (td/constantCHOP :id "level" :const0value gain)))"""
POINTS = '(component [points (sequence %s [pos (xy 0.0 0.0) weight (slider 1.0 0.0 2.0)])] (td/constantCHOP :id "c" :const0value (get (at points 0) :weight)))'


class Interfaces(Rig):
    def voices(self, body):
        self.write_file("src/main.tdl", "(module stage)\n%s\n(defpatch main [] %s)" % (VOICE, body))

    def test_instances_are_set_and_driven_and_the_rest_belongs_to_the_person(self):
        self.voices('(let [l (td/constantCHOP :id "l") a (voice) b (with (voice) :gain 0.25) c (with (voice) :gain (channel l 0))] (outputs :a a :b b :c c))')
        self.sync()
        self.settled()
        a, b, c = self.op("a"), self.op("b"), self.op("c")
        self.assertEqual((a.par.Gain.val, b.par.Gain.val, c.par.Gain.mode), (1.0, 0.25, fake_td.ParMode.EXPRESSION))
        self.assertEqual((b.par.Gain.default, a.par.Look.menuLabels), (1.0, ["Add", "Subtract"]))
        # A position that nobody set is no edit. One that the program set is an edit, and it stays.
        a.par.Gain.val = 1.75
        self.settled()
        b.par.Gain.val = 0.5
        self.sync()
        self.settled()
        self.assertEqual((a.par.Gain.val, b.par.Gain.val), (1.75, 0.5))

    def test_the_program_takes_a_position_over_only_with_a_yes_and_gives_it_back(self):
        one = "(let [a %s] (outputs :a a))"
        self.voices(one % "(voice)")
        self.sync()
        self.op("a").par.Gain.val = 1.75
        self.voices(one % "(with (voice) :gain 0.5)")
        v = self.fails(3, "reset:main/a/@#Gain", "send")
        self.assertEqual((v["approvals_missing"], self.op("a").par.Gain.val), (["reset:main/a/@#Gain"], 1.75))
        self.ok("send", *approving(["reset:main/a/@#Gain"]))
        self.settled()
        self.assertEqual(self.op("a").par.Gain.val, 0.5)
        self.voices(one % "(voice)")
        self.sync()
        self.settled()
        self.assertEqual(self.op("a").par.Gain.val, 1.0)
        # Now it is a position again.
        self.op("a").par.Gain.val = 0.75
        self.settled()

    def test_a_new_start_value_leaves_what_the_program_set(self):
        text = '(let [a (with (component [gain (slider %s 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain)) :gain 1.0)] (outputs :a a))'
        self.source(text % "1.0")
        self.sync()
        self.source(text % "0.5")
        self.sync()
        self.settled()
        self.assertEqual((self.op("a").par.Gain.val, self.op("a").par.Gain.default), (1.0, 0.5))

    def test_a_control_that_goes_takes_its_value_along(self):
        text = '(let [a (with (component [gain (slider 1.0 0.0 2.0) %s] (td/constantCHOP :id "c" :const0value gain)) :gain 0.5 %s)] (outputs :a a))'
        self.source(text % ("size (slider 1.0 0.0 2.0)", ":size 0.25"))
        self.sync()
        self.source(text % ("", ""))
        self.sync()
        self.settled()
        self.assertEqual([p.name for p in self.op("a").customPars], ["Gain"])

    def test_a_clone_has_the_controls_of_its_master(self):
        self.voices('(let [a (voice) b (td/baseCOMP :id "b" :clone (ref a) :gain 1.5)] (outputs :a a :b b))')
        self.sync()
        self.settled()
        self.assertEqual((self.op("b").par.Gain.val, self.op("a").par.Gain.val), (1.5, 1.0))
        self.voices('(let [a (voice) b (td/baseCOMP :id "b")] (outputs :a a :b b))')
        self.approve_all()
        self.settled()
        self.assertEqual((self.op("b").par.clone.val, self.op("b").customPars), ("", []))

    def filled_clone(self):
        """A clone as TouchDesigner fills it, and a program that has no use for it any more."""
        text = '(let [a (voice)%s] (outputs :a a))'
        self.voices(text % ' b (td/baseCOMP :id "b" :clone (ref a) :gain 1.5)')
        self.sync()
        on = self.op("b").par.enablecloning
        on.default = on.val = True
        fake_td.fill(self.op("b"), self.op("a"))
        self.settled()
        self.voices(text % "")
        return self.op("b")

    def test_a_filled_clone_can_go_again(self):
        clone = self.filled_clone()
        # While nothing copies, the same operators may be the work of a person.
        clone.par.enablecloning.default = clone.par.enablecloning.val = False
        self.fails(3, "contains operators that the program did not make", "plan")
        clone.par.enablecloning.default = clone.par.enablecloning.val = True
        self.approve_all()
        self.settled()
        self.assertIsNone(self.op("b"))

    def test_what_a_person_has_in_a_clone_keeps_it(self):
        """The help: an immune node is unique, and may exist in a clone only."""
        clone, message = self.filled_clone(), "contains operators that the program did not make"
        kept = clone.children[0]
        kept.cloneImmune = True
        self.fails(3, message, "plan")
        kept.cloneImmune = False
        box = clone.create("baseCOMP", "mine")
        self.fails(3, message, "plan")
        box.destroy()
        # Another operator of the same name, and one deep inside.
        name = kept.name
        kept.destroy()
        other = clone.create("nullTOP", name)
        self.fails(3, message, "plan")
        other.destroy()
        plan = self.ok("plan")
        clone.create("nullTOP", "late")
        # The bridge looks again, whatever the plan knew.
        self.assertIn("b", str(plan["operations"]))
        self.fails(3, message, "send", "--approve", "delete:main/b")
        self.assertIsNotNone(self.op("b/late"))

    def test_equal_shape_does_not_make_the_work_of_a_person_a_copy(self):
        """An operator of the same name and type, at any depth: immune, changed, or a utility node. What went into a clone by copying may go."""
        clone, message = self.filled_clone(), "contains operators that the program did not make"
        master = self.op("a")
        inner = [c.create("baseCOMP", "inner") for c in (master, clone)]
        deep = [c.create("constantCHOP", "deep") for c in inner]
        self.ok("plan")
        for o, name, value in ((deep[1], "cloneImmune", True), (inner[1], "cloneImmune", True), (deep[1], "comment", "mine"), (deep[1].par.const0value, "val", 7.0)):
            old = getattr(o, name)
            setattr(o, name, value)
            self.fails(3, message, "plan")
            setattr(o, name, old)
        self.ok("plan")
        for home in (clone, inner[1]):
            note = home.create("annotateCOMP", "note")
            note.utility = True
            self.fails(3, message, "plan")
            note.destroy()
        self.approve_all()
        self.assertIsNone(self.op("b"))

    def test_a_clone_and_its_master_go_together(self):
        """The master goes first, so the clone cannot be compared with it any more."""
        self.filled_clone()
        self.voices('(outputs :k (td/constantCHOP :id "k"))')
        self.approve_all()
        self.assertEqual([o.name for o in self.inside()], ["k"])

    def test_a_component_with_a_class_loses_all_its_controls(self):
        text = '(let [p (component :class containerCOMP %s (td/constantCHOP :id "c"))] (outputs :p p))'
        self.source(text % "[gain (slider 1.0 0.0 2.0)]")
        self.sync()
        self.source(text % "")
        self.sync()
        self.settled()
        self.assertEqual(self.op("p").customPars, [])

    def test_a_nested_component_follows_its_parent(self):
        self.voices("(let [deck (component [main-gain (slider 0.5 0.0 1.0)] (let [left (with (voice) :gain main-gain)] left))] (outputs :d deck))")
        self.sync()
        self.settled()
        self.assertEqual(self.op("deck/left").par.Gain.expr, "parent().par.Maingain")
        self.op("deck").par.Maingain.val = 0.75
        self.settled()

    def test_blocks_of_a_sequence_belong_together_and_those_of_a_person_stay(self):
        self.source("(let [p %s] (outputs :p p))" % (POINTS % 2))
        self.sync()
        self.settled()
        p = self.op("p")
        inner = lambda n: ["Points%d%s" % (i, k) for i in range(n) for k in ("posx", "posy", "weight")]  # noqa: E731
        self.assertEqual([x.name for x in p.customPars], ["Points", *inner(2)])
        self.assertEqual((p.par.Points1weight.val, p.par.Points1weight.normMax), (1.0, 2.0))
        # A block more and a moved value are work of a person and no edit of the program.
        p.seq.Points.numBlocks = 3
        p.par.Points2weight.val = 1.5
        self.settled()
        self.source("(let [p %s] (outputs :p p))" % (POINTS % 1).replace("1.0 0.0 2.0", "1.0 0.0 4.0"))
        self.sync()
        self.settled()
        self.assertEqual((p.seq.Points.numBlocks, p.par.Points2weight.val, p.par.Points2weight.normMax), (3, 1.5, 4.0))
        # Another block means making it again, which loses that value.
        self.source("(let [p %s] (outputs :p p))" % (POINTS % 1).replace("pos (xy 0.0 0.0)", "size (slider 0.0 0.0 1.0)"))
        self.assertEqual(self.fails(3, "reset", "send")["approvals_missing"], ["reset:main/p/@#Points"])
        self.ok("send", *approving(["reset:main/p/@#Points"]))
        self.settled()
        self.assertEqual([x.name for x in p.customPars], ["Points", "Points0size", "Points0weight"])

    def test_the_program_sets_blocks_and_makes_more_of_them(self):
        self.source("(let [p (with %s :points [{:weight 0.5} {} {:pos [3.0 4.0]}])] (outputs :p p))" % (POINTS % 1))
        self.sync()
        self.settled()
        p = self.op("p")
        self.assertEqual((p.seq.Points.numBlocks, p.par.Points0weight.val, p.par.Points2posy.val), (3, 0.5, 4.0))
        self.source("(let [p (with %s :points [{:weight 0.5}])] (outputs :p p))" % (POINTS % 1))
        self.sync()
        self.settled()
        self.assertEqual((p.seq.Points.numBlocks, p.par.Points0weight.val), (1, 0.5))

    def test_a_sequence_of_a_person_is_not_taken_over(self):
        self.source('(let [p (component :id "p" [gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain))] (outputs :p p))')
        self.sync()
        page = self.op("p").appendCustomPage("Mine")
        page.appendSequence("Points")
        page.appendFloat("Weight")
        self.op("p").seq.Points.blockSize = 1
        self.source("(let [p %s] (outputs :p p))" % (POINTS % 1))
        self.fails(3, "made by hand", "send")

    def test_python_parameters(self):
        self.source('(let [a (component [hook (python) gain (slider 1.0 0.0 2.0)] (td/constantCHOP :id "c" :const0value gain))] (outputs :a a))')
        self.sync()
        self.settled()
        self.assertEqual((self.op("a").par.Hook.style, self.op("a").par.Hook.val), ("Python", ""))


if __name__ == "__main__":
    unittest.main()
