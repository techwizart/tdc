"""Flags of operators: sent, followed, given back, and how locked operators take changes."""
import json
import os
import unittest

from rig import td
from scenes import Scenes


class Components(Scenes):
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
        self.assertIn("{:bypass true}", self.read_file("src/main.tdl"))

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
        ops = self.sync()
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
        code, v = self.tdl(*self.apply_args())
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
        self.tdl(*self.apply_args())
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
        self.fails(1, "cannot switch the flag lock of a phongMAT", *self.apply_args())
        td.hooks.clear()
        self.assertEqual((self.writes(), self.inside()), (before, []))

    def test_a_flag_that_fails_in_the_middle_is_partial_and_can_be_sent_again(self):
        self.source('(let [k (td/constantCHOP :id "k" :flags {:viewer true}) n (td/nullCHOP :id "n" :inputs [k])] (outputs :v n))')
        self.plan()

        def stuck(o, name, v):
            if name == "viewer" and v and o.name == "k":
                raise RuntimeError("not now")

        td.hooks["flag"] = stuck
        code, v = self.tdl(*self.apply_args())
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
        _, repair = self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        repair()
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.settled()
        self.assertEqual((self.op("ball/shape").render, self.op("ball/torus1")), (True, None))

    def test_an_earlier_bridge_is_named(self):
        self.drawn()
        with self.bridge_without("flags"):
            self.fails(4, "version 2.9", "plan")
            self.source('(let [k (td/constantCHOP :id "k")] (outputs :v k))')
            self.plan()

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


if __name__ == "__main__":
    unittest.main()
