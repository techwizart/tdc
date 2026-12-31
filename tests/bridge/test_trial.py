"""Other values of controls while somebody looks: `tdl observe --with`. Whatever happens, the earlier values come back and nothing remembers the others."""
import hashlib
import json
import os
import sys
import time
import unittest

from rig import Rig, fake_td, install, quiet, td

CONTROLS = """shot (choice "wide" ["wide" "face" "hand"]) chapter (slider 1 0 5) level (slider 0.5 0.0 1.0) free (slider 0.5 0.0 1.0 :clamp false)
    wet (toggle false) title (text "a") size (xy 0.0 0.0 :min -1.0 :max 1.0) look (combo "x" ["x" "y"])
    go (button) press (hold) source (pick CHOP "") movie (file "") code (python "") rows (sequence 2 [gain (slider 0.0 0.0 1.0)])"""
PROGRAM = """  (let [stage (component [%s] (let [a (td/constantCHOP :id "a" :const0value level)] a))
        deck (component [speed (slider 0.5 0.0 2.0)] (td/constantCHOP :id "b" :const0value speed))
        out (td/constantTOP :id "out")]
    (outputs :s stage :d deck :o out))"""
START = {"Shot": "wide", "Chapter": 1, "Level": 0.5, "Free": 0.5, "Wet": False, "Title": "a", "Sizex": 0.0, "Look": "x", "Rows1gain": 0.0}


class Trials(Rig):
    def setUp(self):
        super().setUp()
        self.source(PROGRAM % CONTROLS)
        self.approve_all()
        self.jpg = os.path.join(self.tmp, "look.jpg")

    def par(self, name, of="stage"):
        return self.op(of).par[name]

    def values(self):
        return {k: self.par(k).val for k in START}

    def trials(self):
        return self.runtime.trials

    def look(self, *values, settle="0", at="stage", more=()):
        return ["observe", at, *(x for v in values for x in ("--with", v)), "--settle", settle, *more]

    def during(self, act, *args):
        """Starts the command, does something as soon as the values are set, and returns what the command says."""
        p = self.start(*args)
        end = time.monotonic() + 30
        while not self.trials().active:
            td.frame()
            time.sleep(0.001)
            self.assertLess(time.monotonic(), end, "no trial began")
        act()
        return self.finish(p)

    def traces(self):
        """What a trial must not touch: the journal of the bridge, and everything that `tdl` keeps."""
        rows = self.runtime.journal._db.execute("SELECT count(*) FROM requests").fetchone()[0], self.writes()
        files = {}
        for at, _, names in os.walk(os.path.join(self.dir, ".tdl")):
            for n in names:
                with open(os.path.join(at, n), "rb") as f:
                    files[os.path.join(at, n)] = hashlib.sha256(f.read()).hexdigest()
        return rows, files

    # ---- a look

    def test_values_are_there_for_the_look_and_gone_afterwards(self):
        fake_td.SINGLE.add(("baseCOMP", "Level"))
        self.par("Level").val = 0.3
        before, traces = self.values(), self.traces()
        given = ["main/stage#Shot=face", "main/stage/@#Chapter=2", "stage#Level=0.7", "stage#Free=9", "stage#Wet=true", "stage#Title=a=b#c", "stage#Sizex=-1", "stage#Look=other", "stage#Rows1gain=1", "main/deck#Speed=2.0"]
        v = self.ok(*self.look(*given))
        seen = v["operators"][0]["controls"]
        self.assertEqual({k: seen[k]["value"] for k in START if k != "Level"}, {"Shot": "face", "Chapter": 2, "Free": 9, "Wet": True, "Title": "a=b#c", "Sizex": -1, "Look": "other", "Rows1gain": 1})
        self.assertAlmostEqual(seen["Level"]["value"], 0.7, 6)
        self.assertEqual((self.values(), self.par("Speed", "deck").val), (before, 0.5))
        t = v["trial"]
        self.assertEqual((len(t["set"]), len(t["restored"]), t["changed_by_hand"], t["not_restored"], t["ended_by"]), (10, 10, [], [], "client"))
        self.assertEqual(t["set"][0], {"name": "stage", "param": "Shot", "before": "wide", "value": "face"})
        self.assertIn("does not return", t["note"])
        self.assertEqual(self.traces(), traces, "a look leaves no trace")
        self.settled()

    def test_without_values_nothing_is_different(self):
        v = self.ok("observe", "stage")
        self.assertNotIn("trial", v)
        self.assertEqual(self.trials().ended, {})

    def test_a_picture_shows_the_values(self):
        seen = []
        self.op("out").saveByteArray = lambda kind, quality=1.0: seen.append(self.par("Shot").val) or bytearray(b"picture")
        v = self.ok(*self.look("main/stage#Shot=hand", at="main/out", more=("--preview", self.jpg)))
        self.assertEqual((seen, v["operators"][0]["preview"]["bytes"], self.par("Shot").val), (["hand"], 7, "wide"))

    # ---- what is refused

    def test_one_wrong_value_refuses_all(self):
        self.source_of_others()
        for wrong, why in (
            ("stage#Shot=nose", "there are wide, face, hand"), ("stage#Chapter=6", "from 0 to 5"), ("stage#Chapter=2.5", "whole number"), ("stage#Level=1.5", "from 0.0 to 1.0"),
            ("stage#Level=nan", "takes a number"), ("stage#Level=1e999", "from 0.0 to 1.0"), ("stage#Wet=1", "true or false"), ("stage#Sizey=2", "from -1.0 to 1.0"), ("stage#Title=" + "x" * 1000, "at most 999"),
            ("stage#Go=true", "kind `pulse`"), ("stage#Press=true", "kind `momentary`"), ("stage#Source=a", "kind `pick`"), ("stage#Movie=a.mov", "kind `file`"), ("stage#Code=1", "kind `python`"),
            ("stage#Rows=3", "kind `sequence`"), ("stage#Rows7gain=1", "not the control"), ("stage#Nothing=1", "there is none"), ("stage#tx=1", "no control tx"), ("stage#Mine=1", "no control Mine"),
            ("out#colorr=1", "no control colorr"), ("stage/a#const0value=1", "no control const0value"), ("theirs#Speed=1", "does not belong to this program"), ("nobody#Speed=1", "no operator nobody"),
            ("main/stage/@#Look=x", "named twice"),
        ):
            with self.subTest(wrong=wrong):
                v = self.fails(2, "", *self.look("stage#Look=y", "main/deck#Speed=2.0", wrong))
                self.assertIn(why if why != "there is none" else "no control Nothing of this program: Shot, Chapter", v["diagnostics"][0]["message"])
                self.assertEqual((self.values(), self.par("Speed", "deck").val, self.trials().active), (START, 0.5, {}))
        self.assertEqual(self.theirs.par.Speed.val, 0.25)

    def source_of_others(self):
        self.theirs = self.op().create("baseCOMP", "theirs")
        self.theirs.appendCustomPage("Mine").appendFloat("Speed")
        self.theirs.par.Speed.val = 0.25
        self.op("stage").appendCustomPage("Mine").appendFloat("Mine")

    def test_a_driven_control_is_refused(self):
        p = self.par("Level")
        for how in ("expression", "bind", "export"):
            with self.subTest(how=how):
                p.expr, p.bindExpr = "me.time.seconds", "op('x').par.y"
                p.mode = fake_td.ParMode[how.upper()]
                self.fails(2, "driven by its " + how, *self.look("stage#Shot=face", "stage#Level=0.9"))
                self.assertEqual((p.mode.name.lower(), p.expr, self.par("Shot").val), (how, "me.time.seconds", "wide"))

    def test_mistakes_in_the_command_touch_nothing(self):
        with open(self.jpg, "w") as f:
            f.write("an older picture")
        for args, why in ((self.look("stage:Shot=face"), "OPERATOR#Name=VALUE"), (self.look("stage#Shot"), "OPERATOR#Name=VALUE"), (self.look("stage#Shot=face", settle="31"), "0 to 30 seconds"), (self.look("stage#Shot=face", settle="nan"), "0 to 30 seconds")):
            self.fails(2, why, *args, "--preview", self.jpg)
        self.assertTrue(os.path.exists(self.jpg))
        self.edit_file("tdl.toml", "mutations = true", "mutations = false")
        self.fails(2, "writes are disabled", *self.look("stage#Shot=face"))
        self.ok("observe", "stage")
        self.assertEqual((self.values(), self.trials().ended), (START, {}))

    def test_an_older_bridge_is_named(self):
        tools = sys.modules["tdl_bridge_live.protocol"].TOOLS
        new = {k: tools.pop(k) for k in ("tdl_trial", "tdl_end_trial")}
        self.addCleanup(tools.update, new)
        self.fails(4, "needs version 3.3.0", *self.look("stage#Shot=face"))
        self.ok("observe", "stage")

    def test_a_value_that_does_not_take_gives_the_others_back(self):
        td.hooks["normalize"] = lambda p, v: 0.25 if p.name == "Level" and v == 0.9 else v
        self.fails(2, "reads back as 0.25", *self.look("stage#Shot=face", "stage#Level=0.9", "stage#Chapter=3"))
        self.assertEqual((self.values(), self.trials().active), (START, {}))

    # ---- the end

    def test_an_error_during_the_look_gives_the_values_back(self):
        v = self.fails(2, "no operator nobody", *self.look("stage#Shot=face", at="nobody", more=("--preview", self.jpg)))
        self.assertEqual((v["ok"], len(v["trial"]["restored"]), self.values()), (False, 1, START))
        # A look that works without a picture is no success either, and the values are back as well.
        v = self.fails(2, "only image operators", *self.look("stage#Shot=face", more=("--preview", self.jpg)))
        self.assertEqual((v["trial"]["ended_by"], os.path.exists(self.jpg), self.values()), ("client", False, START))

    def test_ending_twice_is_harmless(self):
        self.ok(*self.look("stage#Shot=face"))
        key, first = next(iter(self.trials().ended.items()))
        self.par("Shot").val = "hand"
        self.assertEqual((self.trials().end(key), self.par("Shot").val), (first, "hand"))
        self.assertEqual(self.trials().end("never")["ended_by"], "nothing")

    def test_a_lost_client_leaves_nothing_behind(self):
        p = self.start(*self.look("stage#Shot=face", "main/deck#Speed=2.0", settle="20"))
        while not self.trials().active:
            td.frame()
            time.sleep(0.001)
        p.kill()
        p.communicate()
        t = next(iter(self.trials().active.values()))
        self.assertLessEqual(t.end - time.monotonic(), 120)
        td.frame()
        self.assertEqual(self.par("Shot").val, "face", "the deadline is not over")
        # A paused timeline does not stop the clock.
        td.paused, t.end = True, time.monotonic()
        td.frame()
        self.assertEqual((self.values(), self.par("Speed", "deck").val, self.trials().active), (START, 0.5, {}))
        self.assertEqual(self.trials().ended[t.key]["ended_by"], "deadline")
        self.settled()

    def test_what_somebody_changes_meanwhile_stays(self):
        def by_hand():
            self.par("Level").val = 0.8
            self.par("Wet").expr = "me.time.play"

        code, v = self.during(by_hand, *self.look("stage#Shot=face", "stage#Level=0.7", "stage#Wet=true", settle="0.3"))
        t = v["trial"]
        self.assertEqual((code, [r["param"] for r in t["restored"]], {r["param"]: r["now"] for r in t["changed_by_hand"]}), (0, ["Shot"], {"Level": 0.8, "Wet": "expression"}))
        self.assertEqual((self.par("Shot").val, self.par("Level").val, self.par("Wet").expr), ("wide", 0.8, "me.time.play"))

    def test_an_operator_that_is_gone_is_an_error_and_the_others_come_back(self):
        # One with a new name is still the same operator.
        def by_hand():
            self.op("stage").name = "scene"
            self.op("deck").destroy()

        code, v = self.during(by_hand, *self.look("stage#Shot=face", "main/deck#Speed=2.0", settle="0.3", at="out"))
        self.assertEqual((code, v["ok"], v["diagnostics"][0]["code"]), (5, False, "E721"))
        self.assertEqual([(r["name"], r["why"]) for r in v["trial"]["not_restored"]], [("deck", "the operator is gone")])
        self.assertIn("deck#Speed was 0.5", json.dumps(v["diagnostics"]))
        self.assertEqual((self.op("scene").par.Shot.val, v["operators"][0]["name"]), ("wide", "out"))

    def test_a_value_that_does_not_come_back_is_an_error_although_the_look_worked(self):
        def jam():
            td.hooks["normalize"] = lambda p, v: "face" if p.name == "Shot" else v

        code, v = self.during(jam, *self.look("stage#Shot=face", "stage#Chapter=2", settle="0.3", at="out", more=("--preview", self.jpg)))
        self.assertEqual((code, v["trial"]["not_restored"][0]["why"], self.par("Chapter").val), (5, "it reads back as 'face'", 1))
        self.assertTrue(os.path.exists(self.jpg), "the picture shows what was asked for")

    # ---- others

    def test_a_plan_ends_the_trial_first(self):
        plans = []
        code, v = self.during(lambda: plans.append(self.plan()), *self.look("stage#Shot=face", settle="0.5", at="out", more=("--preview", self.jpg)))
        self.assertEqual((plans[0]["operations"], plans[0]["overrides"]), ([], self.plan()["overrides"]))
        self.assertEqual((code, v["trial"]["ended_by"], len(v["trial"]["restored"])), (2, "request", 1))
        self.assertIn("another request", v["diagnostics"][0]["message"])
        # The picture could show the earlier values, so there is none.
        self.assertEqual((os.path.exists(self.jpg), "preview_jpeg_base64" in json.dumps(v)), (False, False))
        self.assertEqual(self.values(), START)

    def test_every_request_that_reads_a_plan_or_writes_ends_it(self):
        self.source(PROGRAM % CONTROLS.replace('"face" "hand"', '"face" "hand" "foot"'))
        self.plan()
        for args in (self.apply_args(), ["layout"], ["snapshot"], ["arrange", self.op().path, "--apply"], ["verify"]):
            with self.subTest(args=args[0]):
                states = []
                # So that there is something to arrange.
                self.op("deck").nodeX = -9000
                code, v = self.during(lambda: states.append(self.tdl(*args)[0]), *self.look("stage#Level=0.9", settle="0.5"))
                self.assertEqual((v["trial"]["ended_by"], self.par("Level").val), ("request", 0.5), states)

    def test_a_trial_that_begins_between_the_plan_and_the_write_ends_before_the_write(self):
        self.source(PROGRAM.replace(":o out", ':o out :t (td/timerCHOP :id "t" :start (pulse))') % CONTROLS)
        self.plan()
        r, late, met = self.runtime, sys.modules["tdl_bridge_live.trial"].Trial, []
        submit, run, pulse = r.dispatcher.submit, r.applier.run, r.applier.pulse

        def before(work):
            # Each request finds a trial, as if somebody had begun it a moment ago.
            if not r.trials.active:
                r.trials.active["late"] = late("late", self.op().path, [], time.monotonic() + 60)
            return work()

        r.dispatcher.submit = lambda work, *more: submit(lambda: before(work), *more)
        r.applier.run = lambda *a: met.append(("apply", len(r.trials.active))) or run(*a)
        r.applier.pulse = lambda *a: met.append(("pulse", len(r.trials.active))) or pulse(*a)
        said = self.tdl(*self.apply_args()), self.tdl("pulse", "main/t", "start")
        self.assertEqual(met, [("apply", 0), ("pulse", 0)], said)

    def test_another_look_ends_nothing_and_a_second_trial_is_refused(self):
        said = []

        def others():
            said.append(self.ok("observe", "stage")["operators"][0]["controls"]["Shot"]["value"])
            said.append(self.fails(2, "somebody else tries values in /project1/tdl_sandbox", *self.look("main/deck#Speed=2.0"))["ok"])

        code, v = self.during(others, *self.look("stage#Shot=face", settle="1.5"))
        self.assertEqual((said, code, v["trial"]["ended_by"], self.values(), self.par("Speed", "deck").val), (["face", False], 0, "client", START, 0.5))

    def test_a_bridge_that_stops_gives_the_values_back_first(self):
        for stop, why in ((lambda: quiet(install.disable), "stop"), (lambda: quiet(install.restart), "stop"), (lambda: self.saves(), "save")):
            with self.subTest(why=why):
                trials = self.trials()
                code, v = self.during(stop, *self.look("stage#Shot=face", settle="0.3"))
                self.assertEqual((self.values(), code == 0, trials.active), (START, False, {}))
                self.assertEqual([r["ended_by"] for r in trials.ended.values()], [why])
                quiet(install.restart)

    def saves(self):
        """What TouchDesigner does before it saves the project."""
        d = td.op("/tdl_bridge/callbacks")
        self.assertTrue(d.par.projectpresave.val)
        d.module.onProjectPreSave()
        self.assertEqual(self.values(), START, "the file gets the earlier values")

    def test_a_deleted_bridge_gives_the_values_back(self):
        p = self.start(*self.look("stage#Shot=face", settle="20"))
        while not self.trials().active:
            td.frame()
            time.sleep(0.001)
        p.kill()
        p.communicate()
        td.op("/tdl_bridge").destroy()
        td.frame()
        self.assertEqual(self.values(), START)


if __name__ == "__main__":
    unittest.main()
