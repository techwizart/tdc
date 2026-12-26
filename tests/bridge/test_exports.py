"""Expressions as text with declared reads, channel exports, numbers with all their digits and pulses, all the way through the bridge."""
import json
import re
import unittest

from rig import Rig, approving, fake_td, td

PM = fake_td.ParMode


class Exports(Rig):
    MOVES = """(let [lfo (td/constantCHOP :id "lfo") ball (td/mathCHOP :id "ball" :inputs [lfo] :gain (export (channel lfo %s)))
      box (component :class geometryCOMP :tx (export (channel lfo "x")) [speed (slider 0.5 0.0 2.0)]
            (let [in (td/mathCHOP :id "in" :inputs [lfo] :gain speed :preoff (export (channel lfo "y")))] in))] (outputs :v ball :b box))"""

    def par(self, name, key):
        return self.op(name).par[key]

    def test_exports_are_made_changed_and_removed(self):
        self.source(self.MOVES % '"a"')
        self.sync()
        for name, key, channel in (("ball", "gain", "a"), ("box", "tx", "x"), ("box/in", "preoff", "y")):
            p = self.par(name, key)
            by = p.exportOP
            self.assertEqual((p.mode, by.parent(), by.export), (PM.EXPORT, p.owner.parent(), True), name)
            self.assertEqual((by.par.renameto.val, by.par.channames.val), ("%s:%s" % (p.owner.name, key), channel))
        self.settled()
        # Another channel changes the exporting operator and not the parameter.
        self.source(self.MOVES % '"b"')
        self.assertEqual([(o["id"], o["field"]) for o in self.sync()], [("main/ball/export/gain", "channames")])
        self.assertEqual(self.par("ball", "gain").mode, PM.EXPORT)
        self.settled()
        # The network says the same after an import: the operator that exports is in it, and the parameter is left to it.
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in", "--module", "stage")
        with open(self.tmp + "/in/stage.tdl", encoding="utf-8") as f:
            text = f.read()
        self.assertIn(":flags {:export true}", text)
        before = self.read_file("src/main.tdl")
        self.write_file("src/main.tdl", text)
        self.settled()
        self.write_file("src/main.tdl", before)
        # Without the export the parameter has a value of its own again, and the helper goes.
        self.source(self.MOVES.replace("(export (channel lfo %s))", "0.25"))
        self.ok("send", *approving(self.fails(3, "delete:main/ball/export/gain", "send")["approvals_missing"]))
        p = self.par("ball", "gain")
        self.assertEqual((p.mode, p.val, p.exportOP), (PM.CONSTANT, 0.25, None))
        self.assertIsNone(self.op("ball_export_gain"))
        self.settled()
        # An expression in place of a constant becomes an export as well.
        self.source(self.MOVES % '"a"')
        self.sync()
        self.assertEqual(self.par("ball", "gain").mode, PM.EXPORT)
        self.settled()

    def test_an_export_that_does_not_come_about_is_no_success(self):
        self.source(self.MOVES % '"a"')
        real = fake_td.OP._export
        fake_td.OP._export = lambda self: None
        try:
            self.fails(5, "reads back as", "send")
        finally:
            fake_td.OP._export = real
        with self.bridge_without("exports"):
            self.fails(4, "needs version 2.18", "send")

    def test_an_operator_that_exports_by_name(self):
        """Many channels at once, as the help describes it: the program names them, and says at the targets that something else moves them."""
        self.source("""(let [src (td/constantCHOP :id "src") a (td/mathCHOP :id "a" :inputs [src] :gain (keep-observed)) b (td/mathCHOP :id "b" :inputs [src] :gain (keep-observed))
          all (td/selectCHOP :id "all" :chops (ref src) :renameto "a:gain b:gain" :exportmethod "autoname" :flags {:export true})] (outputs :a a :b b :c all))""")
        self.sync()
        self.assertEqual([self.par(n, "gain").mode for n in "ab"], [PM.EXPORT] * 2)
        self.settled()
        self.edit_file("src/main.tdl", ":export true", ":export false")
        self.sync()
        self.assertEqual([self.par(n, "gain").mode for n in "ab"], [PM.CONSTANT] * 2)
        self.settled()


class Expressions(Rig):
    def test_any_python_goes_through_and_follows_its_operator(self):
        body = """(let [clock (td/constantCHOP :id "%s")
          leg (component [speed (slider 0.5 0.0 2.0)] (let [m (td/mathCHOP :id "m" :inputs [clock]
            :gain (opaque :expression "math.sin(absTime.seconds) if {c}['tx'] > 0 else {'a': 1}['a']" :reads {:c (ref clock)})
            :preoff (opaque :expression "[x for x in (1, 2)][0]"))] m))] (outputs :v leg))"""
        self.source(body % "clock")
        self.sync()
        want = "math.sin(absTime.seconds) if op('../%s')['tx'] > 0 else {'a': 1}['a']"
        self.assertEqual(self.op("leg/m").par.gain.expr, want % "clock")
        self.assertEqual(self.op("leg/m").par.preoff.expr, "[x for x in (1, 2)][0]")
        self.settled()
        # A person renames the operator; the declared read goes along.
        self.op("clock").name = "tick"
        self.sync()
        self.assertEqual(self.op("leg/m").par.gain.expr, want % "tick")
        self.settled()
        # An import repeats the text letter by letter.
        self.ok("snapshot", "--out", self.tmp + "/live.json")
        self.ok("import", self.tmp + "/live.json", "--out", self.tmp + "/in", "--module", "stage")
        with open(self.tmp + "/in/stage.tdl", encoding="utf-8") as f:
            text = f.read()
        self.assertIn('(opaque :expression "%s")' % self.op("leg/m").par.gain.expr, text)
        self.write_file("src/main.tdl", text)
        self.settled()

    def test_numbers_keep_the_digits_that_a_parameter_holds(self):
        self.source('(outputs :v (td/constantCHOP :id "x" :const0value 16777217.0 :const1value 1700000000.123 :const2value 0.1))')
        self.sync()
        p = self.op("x").par
        self.assertEqual((p.const0value.val, p.const1value.val, p.const2value.val), (16777217.0, 1700000000.123, 0.1))
        self.settled()


class Sendable(Rig):
    def test_a_check_says_what_cannot_be_sent(self):
        self.source('(let [a (td/constantCHOP :id "a" :const 3)] (outputs :v a))')
        v = self.ok("check")
        self.assertFalse(v["can_be_sent"])
        self.assertIn("counts the numbered blocks", v["not_sendable"][0])
        self.source('(outputs :v (td/timerCHOP :id "t" :start (pulse)))')
        v = self.ok("check")
        self.assertEqual((v["can_be_sent"], v["not_sendable"], v["pulses"]), (True, [], [["main/t", "start"]]))

    def test_an_annotation_of_the_program_can_go_again(self):
        body = '(let [a (td/constantCHOP :id "a") %s] (outputs :v a))'
        self.source(body % 'n (td/annotateCOMP :id "n")')
        self.sync()
        self.settled()
        self.source(body % "")
        self.ok("send", *approving(self.fails(3, "delete:main/n", "send")["approvals_missing"]))
        self.assertIsNone(self.op("n"))


class Pulses(Rig):
    def setUp(self):
        super().setUp()
        self.pressed = []
        self.source('(outputs :v (td/timerCHOP :id "t" :start (pulse)))')
        td.hooks["pulse"] = lambda p: self.pressed.append((p.owner.name, p.name))

    def test_a_pulse_is_pressed_only_when_asked_and_once_for_each_request(self):
        self.fails(1, "run `tdl send` first", "pulse", "main/t", "start")
        v = self.ok("send")
        self.assertEqual((v["pulses"], self.pressed), (["not pressed: tdl pulse main/t start"], []))
        v = self.ok("pulse", "main/t", "start")
        self.assertEqual((v["pressed"], self.pressed), (True, [("t", "start")]))
        again = self.ok("pulse", "main/t", "start", "--request-id", v["request_id"])
        self.assertEqual((again["pressed"], len(self.pressed)), (False, 1))
        # Nor after TouchDesigner started again, which makes a new session.
        self.runtime.journal._db.execute("UPDATE requests SET session='td-earlier'")
        again = self.ok("pulse", "main/t", "start", "--request-id", v["request_id"])
        self.assertEqual((again["pressed"], len(self.pressed)), (False, 1))
        # A new request is a new press.
        self.ok("pulse", "t", "start")
        self.assertEqual(len(self.pressed), 2)
        self.settled()
        self.assertEqual(len(self.pressed), 2)

    def test_what_is_not_declared_or_unclear_is_not_pressed(self):
        self.ok("send")
        self.fails(1, "it declares: main/t start", "pulse", "main/t", "cue")

        def breaks(p):
            self.pressed.append(p.name)
            raise RuntimeError("lost")

        td.hooks["pulse"] = breaks
        v = self.fails(2, "never presses twice", "pulse", "main/t", "start")
        rid = re.search(r"--request-id (\S+?)`", json.dumps(v))[1]
        self.fails(2, "no final result", "pulse", "main/t", "start", "--request-id", rid)
        self.assertEqual(self.pressed, ["start"])


if __name__ == "__main__":
    unittest.main()
