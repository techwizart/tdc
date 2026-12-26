"""What TouchDesigner or a person put into a component goes only when it is known to be untouched, or after a yes."""
import contextlib
import json
import unittest

from rig import approving, fake_td, install, quiet, td  # isort: skip
from bridge import reading  # isort: skip
from scenes import Scenes  # isort: skip


@contextlib.contextmanager
def new_containers_hold(fill):
    """TouchDesigner calls `fill` with every new Container COMP, before anybody sees it."""
    make = fake_td.OP.create

    def create(o, kind, name=None, initialize=True):
        new = make(o, kind, name)
        if kind == "containerCOMP":
            fill(new)
        return new

    fake_td.OP.create = create
    try:
        yield
    finally:
        fake_td.OP.create = make
from bridge import writing


class Components(Scenes):
    def test_untouched_contents_from_touchdesigner_go_with_their_component(self):
        self.scene()
        self.sync()
        self.source('(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))')
        self.approve_all()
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

        def fill(new):
            new.create("tableDAT", "rows1").text = "a\tb"

        with new_containers_hold(fill):
            self.sync()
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
        self.plan(*approving(p["approvals_missing"]))
        self.fails(3, "a note that a person wrote: remember", *self.apply_args())
        self.assertTrue(note.valid)
        note.destroy()
        self.approve_all()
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
        self.plan(*approving(p["approvals_missing"]))
        self.op("stage/ball/torus1").par.rows.val = 7
        self.fails(3, "E710", *self.apply_args())
        self.assertIsNotNone(self.op("stage/ball/shape"))

    # ---- the option :initial :empty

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
        def fill(new):
            a, b = new.create("constantCHOP", "in1"), new.create("nullCHOP", "show1")
            b.inputConnectors[0].connect(a.outputConnectors[0])

        body = '(let [deck (component :class containerCOMP%s (let [k (td/constantCHOP :id "k")] {:k k}))] (outputs :v (get deck :k)))'
        with new_containers_hold(fill):
            self.source(body % "")
            self.sync()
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

    # ---- who made what is in a new component

    EMPTY = '(let [spin (td/constantCHOP :id "spin")] (outputs :v spin))'

    def again(self, path):
        """Somebody deletes an operator and makes one that is equal in everything."""
        o = self.op(path)
        up, kind, name, flags = o.parent(), o.OPType, o.name, dict(o._flags)
        state = reading.state(self.runtime.host, o)
        o.destroy()
        new = up.create(kind, name)
        new._flags.update(flags)
        self.assertEqual(reading.state(self.runtime.host, new), state)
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
        with new_containers_hold(lambda new: new.create("baseCOMP", "tools").create("constantCHOP", "one")):
            self.source('(let [deck (component :class containerCOMP (let [k (td/constantCHOP :id "k")] {:k k}))] (outputs :v (get deck :k)))')
            self.sync()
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
        self.plan(*approving(p["approvals_missing"]))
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

    def test_a_component_goes_only_with_what_touchdesigner_put_there(self):
        """The whole component this time, not only its first contents."""
        self.source('(let [ball (td/geometryCOMP :id "ball") k (td/constantCHOP :id "k")] (outputs :v k :b ball))')
        self.sync()
        self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
        ball, message = self.op("ball"), "contains operators that the program did not make"
        torus = ball.op("torus1")
        self.ok("plan")
        torus.cloneImmune = True
        self.fails(3, message, "plan")
        torus.cloneImmune = False
        note = ball.create("annotateCOMP", "note")
        note.utility = True
        self.fails(3, message, "plan")
        note.destroy()
        self.ok("plan")
        # One of a person in its place, with the same name and type.
        torus.destroy()
        ball.create("torusSOP", "torus1")
        self.fails(3, message, "plan")
        ball.op("torus1").destroy()
        self.approve_all()
        self.assertIsNone(self.op("ball"))

    BALL = '(let [%sk (td/constantCHOP :id "k")] (outputs :v k%s))'

    def reopened(self):
        """A component as the program made it, in a project that was opened again, and a program without it."""
        self.source(self.BALL % ('ball (td/geometryCOMP :id "ball") ', " :b ball"))
        self.sync()
        td.reopen()
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.settled()
        self.source(self.BALL % ("", ""))
        return self.op("ball")

    def test_an_equal_operator_made_after_opening_the_project_keeps_its_component(self):
        ball = self.reopened()
        ball.op("torus1").destroy()
        mine = ball.create("torusSOP", "torus1")
        mine.render = mine.display = True
        n = self.writes()
        self.fails(3, "opened again", "plan")
        self.fails(3, "opened again", "send", "--approve", "delete:main/ball")
        self.assertTrue(mine.valid and self.writes() == n)
        # The host refuses it as well, whatever a client says.
        with self.assertRaisesRegex(Exception, "still has contents: torus1"):
            writing.delete(self.runtime.host, next(iter(self.runtime.scopes.values())), "ball", self.runtime.host.handle(ball))
        self.assertTrue(mine.valid)
        # The person removes it, and the way is free.
        mine.destroy()
        self.approve_all()
        self.assertIsNone(self.op("ball"))

    def test_work_of_a_person_is_kept_after_opening_the_project(self):
        ball = self.reopened()
        torus = ball.op("torus1")
        self.fails(3, "opened again", "plan")
        torus.comment = "mine"
        self.fails(3, "did not make", "plan")
        torus.destroy()
        for kind, how in (("annotateCOMP", "utility"), ("baseCOMP", "cloneImmune")):
            o = ball.create(kind, "extra")
            setattr(o, how, True)
            o.create("constantCHOP", "deep")
            self.fails(3, "did not make", "plan")
            o.destroy()
        self.approve_all()
        self.assertIsNone(self.op("ball"))

    def test_a_record_without_identities_proves_nothing(self):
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


if __name__ == "__main__":
    unittest.main()
