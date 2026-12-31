"""Controls of components: every kind of them, and what happens to the values, pages and exports that a person gave them."""
import json
import types
import unittest

from rig import Rig, approving, fake_td, td  # isort: skip
from bridge import panel  # isort: skip


class Components(Rig):
    def panel(self, controls, use="speed"):
        self.source('(let [box (component [%s] (let [a (td/constantCHOP :id "a" :const0value %s)] a))] (outputs :v box))' % (controls, use))

    def rooted(self, controls, use):
        self.source('(component [%s] (let [a (td/constantCHOP :id "a" :const0value %s) box (component (td/constantCHOP :id "b" :const0value %s))] (outputs :v a :w box)))' % (controls, use, use))

    def yes(self, *tokens):
        """Sends, after checking that exactly these approvals are asked for and that nothing happened before."""
        writes = self.writes()
        v = self.fails(3, tokens[0], "send")
        self.assertEqual((sorted(v["approvals_missing"]), self.writes()), (sorted(tokens), writes))
        self.ok("send", *approving(tokens))
        self.settled()

    def test_controls_are_made_and_their_positions_belong_to_the_person(self):
        self.panel('speed (slider 0.5 0.0 2.0) steps (slider 3 1 8) glow (toggle true) look (choice "a" ["a" "b"]) note (text "hi") tint (color 1.0 0.4 0.2)')
        self.sync()
        self.settled()
        box = self.op("box")
        self.assertEqual([p.name for p in box.customPars], ["Speed", "Steps", "Glow", "Look", "Note", "Tintr", "Tintg", "Tintb"])
        self.assertEqual([box.par[n].val for n in ("Speed", "Steps", "Glow", "Look", "Note", "Tintg")], [0.5, 3, True, "a", "hi", 0.4])
        self.assertEqual((box.par.Speed.normMin, box.par.Speed.normMax, box.par.Look.menuNames), (0.0, 2.0, ["a", "b"]))
        self.assertEqual(self.op("box/a").par.const0value.expr, "parent().par.Speed")
        # Moving a control is no edit of the program.
        before = self.plan()["base_revision"] if "base_revision" in self.plan() else None
        box.par.Speed.val, box.par.Look.val = 1.5, "b"
        self.settled()
        if before is not None:
            self.assertEqual(self.plan()["base_revision"], before)
        # A new range and start value: what was moved stays, what was not moved follows. One goes, one comes, one changes its kind.
        self.panel('look (choice "c" ["b" "c"]) speed (slider 0.7 0.0 4.0) steps (slider 4 1 9) note (toggle false) size (slider 0.1 0.0 1.0)')
        self.assertEqual([o["kind"] for o in self.sync()], ["SetParam"])
        self.settled()
        self.assertEqual([p.name for p in box.customPars], ["Look", "Speed", "Steps", "Note", "Size"])
        self.assertEqual([box.par[n].val for n in ("Look", "Speed", "Steps", "Note", "Size")], ["b", 1.5, 4, False, 0.1])
        self.assertEqual(box.par.Speed.normMax, 4.0)
        # Without controls the page goes too, and the operators inside stay.
        inner = self.op("box/a").id
        self.source('(let [box (component (let [a (td/constantCHOP :id "a" :const0value 1.0)] a))] (outputs :v box))')
        # Positions that a person chose go only with a yes.
        gone = ["delete:main/box/@#Look", "delete:main/box/@#Speed"]
        self.assertEqual(sorted(self.plan()["approvals_missing"]), gone)
        self.sync(*approving(gone))
        self.settled()
        self.assertEqual((box.customPars, box.customPages, self.op("box/a").id), ([], [], inner))
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.sync()
        self.settled()
        self.assertEqual(box.par.Speed.val, 0.5)

    def test_a_control_changed_by_hand_shows_and_a_foreign_one_is_kept(self):
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.sync()
        box = self.op("box")
        box.par.Speed.normMax = 9.0
        self.panel("speed (slider 0.5 0.0 3.0)")
        self.assertTrue(self.tdl("plan")[1].get("conflicts"))
        box.par.Speed.normMax = 2.0
        box.appendCustomPage("Mine").appendFloat("Own")
        box.par.Own.val = 7.0
        self.sync()
        self.settled()
        self.assertEqual((box.par.Own.val, box.par.Speed.normMax), (7.0, 3.0))
        self.panel("own (slider 0.5 0.0 1.0)", "own")
        self.assertEqual(self.fails(3, "adopt", "send")["approvals_missing"], ["adopt:main/box/@#Own"])
        self.assertEqual(box.par.Own.val, 7.0)

    def test_the_positions_of_controls_can_be_read(self):
        self.source('(component [speed (slider 0.5 0.0 2.0) look (choice "a" ["a" "b"])] (let [a (td/constantCHOP :id "a" :const0value speed)] (outputs :a a)))')
        self.ok("send")
        self.op().par.Speed.val = 1.5
        v = self.ok("observe", ".")["operators"][0]
        self.assertEqual({k: x["value"] for k, x in v["controls"].items()}, {"Speed": 1.5, "Look": "a"})
        self.source('(component [speed (slider 0.5 0.0 2.0 :page "Sound")] (let [a (td/constantCHOP :id "a" :const0value speed)] (outputs :a a)))')
        self.fails(1, "stands between the controls", "check")

    def test_every_kind_of_control(self):
        text = """:page "Sound" gain (slider 1.0 0.0 3.0 :clamp false :help "Loudness") track (file "music.wav") :header "More" where (folder) save (save-file "x.toe")
          source (pick CHOP) image (pick TOPMulti "/a/b") thing (pick OP)
          :page "Look" on (toggle true) now (button) while (hold) place (xyz 0.0 1.0 0.0 :min -5.0 :max 5.0 :enable on :line true) size (wh 1.0 2.0) spot (uv 0.5 0.5)
          a (xy 0.0 0.0) b (xyzw 0.0 0.0 0.0 1.0) c (uvw 0.0 0.0 0.0) d (rgba 1.0 0.0 0.0 1.0) word (combo "free" ["x" "y"]) fixed (text "v1" :locked true :label "Version")"""
        body = """(let [s (td/selectCHOP :id "s" :chops source)
                        a (td/constantCHOP :id "a" :const0value (td-expr F32 :body (* gain (get place :y) while)))
                        f (td/audiofileinCHOP :id "f" :file track :play on)] (outputs :s s :a a :f f))"""
        self.source("(component [%s] %s)" % (text, body))
        self.sync()
        self.settled()
        o = self.op()
        self.assertEqual([p.name for p in o.customPages], ["Sound", "Look"])
        self.assertEqual([p.name for p in o.customPages[0].pars], ["Gain", "Track", "Headermore", "Where", "Save", "Source", "Image", "Thing"])
        self.assertEqual([p.style for p in o.customPages[0].pars], ["Float", "File", "Header", "Folder", "FileSave", "CHOP", "TOPMulti", "OP"])
        self.assertEqual((o.par.Gain.clampMax, o.par.Gain.help, o.par.Track.val, o.par.Image.val, o.par.Headermore.label), (False, "Loudness", "music.wav", "/a/b", "More"))
        self.assertEqual((o.par.Placey.val, o.par.Placex.normMin, o.par.Placex.clampMin, o.par.Placex.enableExpr, o.par.Placex.startSection), (1.0, -5.0, True, "me.par.On", True))
        self.assertEqual((o.par.Sizeh.val, o.par.Sizeh.normMax, o.par.Word.val, o.par.Fixed.readOnly, o.par.Fixed.label), (2.0, 2.0, "free", True, "Version"))
        self.assertEqual(self.op("s").par.chops.expr, "parent().par.Source")
        self.assertEqual(self.op("a").par.const0value.expr, "((parent().par.Gain * parent().par.Placey) * parent().par.While)")
        # Moving to another page keeps the position, and an empty page goes.
        o.par.Gain.val, o.par.Placez.val = 7.5, 3.0
        self.source('(component [:page "Look" place (xyz 0.0 2.0 0.0) :page "All" gain (slider 1.0 0.0 3.0 :clamp false) now (button) ] (let [a (td/constantCHOP :id "a" :const0value gain)] (outputs :a a)))')
        self.approve_all()
        self.settled()
        self.assertEqual([(p.name, [x.name for x in p.pars]) for p in o.customPages], [("Look", ["Placex", "Placey", "Placez"]), ("All", ["Gain", "Now"])])
        self.assertEqual((o.par.Gain.val, o.par.Placey.val, o.par.Placez.val, o.par.Placex.enableExpr), (7.5, 2.0, 3.0, ""))
        # Fewer numbers make a new group.
        self.source('(component [place (xy 1.0 2.0) gain (slider 1.0 0.0 3.0 :clamp false)] (let [a (td/constantCHOP :id "a" :const0value gain)] (outputs :a a)))')
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/@#Placez"])
        self.sync("--approve", "delete:main/@#Placez")
        self.settled()
        self.assertEqual(([p.name for p in o.customPars], o.par.Placex.val, o.par.Gain.val), (["Placex", "Placey", "Gain"], 1.0, 7.5))

    # ---- the controls of the project component

    def test_the_project_component_itself_has_controls(self):
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        self.sync()
        root, ids = self.op(), (self.op("a").id, self.op("box/b").id)
        source = td.op("/project1").create("constantCHOP", "outside")
        page = root.appendCustomPage("Mine")
        page.appendFloat("Speed")
        page.appendFloat("Other")
        root.par.Speed.val = 1.25
        self.rooted("speed (slider 0.5 0.0 2.0) glow (toggle true)", "speed")
        self.assertEqual(self.fails(3, "adopt:main/@#Speed", "send")["approvals_missing"], ["adopt:main/@#Speed"])
        self.assertEqual([p.name for p in root.customPars], ["Speed", "Other"])
        self.sync("--approve", "adopt:main/@#Speed")
        self.settled()
        # Nothing is made again, a knob made by hand is taken over with its value, and another one stays.
        self.assertEqual((self.op("a").id, self.op("box/b").id), ids)
        self.assertEqual([root.par[n].val for n in ("Speed", "Glow", "Other")], [1.25, True, 0.0])
        self.assertEqual(self.op("a").par.const0value.expr, "parent().par.Speed")
        self.assertEqual(self.op("box/b").par.const0value.expr, "parent(2).par.Speed")
        root.par.Speed.val = 1.5
        # Looking at another parameter page is no edit either.
        box = self.op("box")
        box._pars["pageindex"] = fake_td.Par(box, "pageindex", {"type": "ParInt", "style": "Int"})
        box.par.pageindex.val = 3
        self.settled()
        self.rooted("size (slider 0.1 0.0 1.0) speed (slider 0.5 0.0 4.0)", "speed")
        self.sync()
        self.settled()
        self.assertEqual(([p.name for p in root.customPars], root.par.Speed.val, root.par.Speed.normMax), (["Other", "Size", "Speed"], 1.5, 4.0))
        self.assertTrue(source.valid)
        self.ok("layout")
        self.settled()
        # A kind that does not fit is refused before anything changes.
        self.rooted("other (toggle true)", "1.0")
        self.fails(3, "made by hand", "plan")
        # Without controls the root is plain again. Removing them needs a yes.
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        p = self.plan()
        self.assertEqual(p["approvals_missing"], ["delete:main/@"])
        self.sync("--approve", "delete:main/@")
        self.settled()
        # What a person made is still there, with the value and the look from before.
        self.assertEqual((sorted(p.name for p in root.customPars), (self.op("a").id, self.op("box/b").id)), (["Other", "Speed"], ids))
        self.assertEqual((root.par.Speed.val, root.par.Speed.page.name, root.par.Speed.normMax), (1.5, "Mine", 1.0))

    def test_adoption_and_removal_never_destroy_what_a_person_made(self):
        root = self.sandbox()
        page = root.appendCustomPage("Mine")
        page.appendFloat("Speed", label="My speed")
        page.appendRGB("Tint")
        root.par.Speed.expr = "absTime.seconds"
        root.par.Tintg.val = 0.25
        self.rooted("speed (slider 0.5 0.0 2.0) tint (color 1.0 1.0 1.0)", "speed")
        self.yes("adopt:main/@#Speed", "adopt:main/@#Tintb", "adopt:main/@#Tintg", "adopt:main/@#Tintr")
        self.assertEqual((root.par.Speed.expr, root.par.Speed.label, root.par.Tintg.val), ("absTime.seconds", "Speed", 0.25))
        # One goes from the program, then all.
        self.rooted("tint (color 1.0 1.0 1.0)", "1.0")
        self.ok("send")
        self.assertEqual((root.par.Speed.expr, root.par.Speed.label, root.par.Speed.page.name), ("absTime.seconds", "My speed", "Mine"))
        self.source('(let [a (td/constantCHOP :id "a" :const0value 1.0) box (component (td/constantCHOP :id "b" :const0value 1.0))] (outputs :v a :w box))')
        self.yes("delete:main/@")
        self.assertEqual((sorted(p.name for p in root.customPars), root.par.Tintg.val), (["Speed", "Tintb", "Tintg", "Tintr"], 0.25))
        self.assertEqual([p.name for p in root.customPages], ["Mine"])

    def test_a_root_without_notes_loses_nothing(self):
        self.rooted("speed (slider 0.5 0.0 2.0)", "speed")
        self.ok("send")
        root = self.op()
        r = root.storage["tdl_bridge"]
        del r["controls"]["adopted"]
        root.par.Speed.val = 1.5
        self.settled()
        self.rooted("size (slider 0.5 0.0 2.0)", "size")
        self.ok("send")
        self.assertEqual((sorted(p.name for p in root.customPars), root.par.Speed.val), (["Size", "Speed"], 1.5))

    # ---- values of a person

    def test_a_moved_control_is_removed_only_after_a_yes(self):
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        self.op("box").par.Size.val = 1.0
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.yes("delete:main/box/@#Size")
        self.assertEqual([p.name for p in self.op("box").customPars], ["Speed"])

    def test_what_only_the_bridge_knows_is_approved_in_advance_as_well(self):
        self.approve_in_advance("delete", "state")
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        self.op("box").par.Size.val = 1.0
        self.op("box").par.Speed.val = 1.5
        # One goes, which the project approves. The other loses its position, which nobody approved.
        self.panel("speed (toggle true)", "1.0")
        writes = self.writes()
        v = self.fails(3, "reset:main/box/@#Speed", "send")
        self.assertEqual((v["approvals_missing"], v["approved_by_project"]), (["reset:main/box/@#Speed"], ["delete:main/box/@#Size"]))
        self.assertEqual((self.writes(), self.op("box").par.Size.val), (writes, 1.0))
        # The change file holds both, so `apply` needs nothing of the project.
        self.plan("--approve", "reset:main/box/@#Speed")
        self.ok(*self.apply_args())
        self.assertEqual([p.name for p in self.op("box").customPars], ["Speed"])
        self.settled()

    def test_a_control_that_others_read_is_protected(self):
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        reader = td.op("/project1").create("mathCHOP", "reader")
        reader.par.gain.expr = "op('tdl_sandbox/box').par.Size * 2"
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.yes("delete:main/box/@#Size")
        self.panel("speed (slider 3 0 8)")
        reader.par.gain.expr = "op('tdl_sandbox/box').par['Speed']"
        self.yes("reset:main/box/@#Speed")

    def test_another_kind_keeps_the_value_where_it_can(self):
        self.panel("speed (slider 0.5 0.0 8.0) name (text \"a\") flow (slider 0.5 0.0 8.0)")
        self.ok("send")
        box = self.op("box")
        box.par.Speed.val, box.par.Name.val, box.par.Flow.expr = 3.0, "b", "me.time.frame"
        self.panel('speed (slider 1 0 8) name (choice "a" ["a" "b"]) flow (slider 2 0 8)')
        self.ok("send")
        self.settled()
        self.assertEqual((box.par.Speed.val, box.par.Speed.style, box.par.Name.val, box.par.Name.style), (3, "Int", "b", "Menu"))
        self.assertEqual((box.par.Flow.expr, box.par.Flow.mode.name), ("me.time.frame", "EXPRESSION"))
        # 3 is no switch position, so this one needs a yes.
        self.panel('speed (toggle true) name (choice "a" ["a" "b"]) flow (slider 2 0 8)', "1.0")
        self.yes("reset:main/box/@#Speed")
        self.assertEqual(box.par.Speed.val, True)

    def test_a_vector_that_shrinks_keeps_the_other_numbers(self):
        self.panel("pos (xyz 1.0 2.0 3.0)", "(get pos :x)")
        self.ok("send")
        box = self.op("box")
        box.par.Posx.val, box.par.Posy.expr = 5.0, "me.time.frame"
        self.panel("pos (xy 1.0 2.0)", "(get pos :x)")
        self.ok("send")
        self.settled()
        self.assertEqual(([p.name for p in box.customPars], box.par.Posx.val, box.par.Posy.expr), (["Posx", "Posy"], 5.0, "me.time.frame"))
        self.panel("pos (xyz 1.0 2.0 3.0)", "(get pos :x)")
        self.ok("send")
        self.assertEqual((box.par.Posx.val, box.par.Posy.expr, box.par.Posz.val), (5.0, "me.time.frame", 3.0))
        box.par.Posz.val = 9.0
        self.panel("pos (xy 1.0 2.0)", "(get pos :x)")
        self.yes("delete:main/box/@#Posz")
        self.assertEqual(box.par.Posx.val, 5.0)

    def test_choices_and_ranges_that_exclude_the_value_need_a_yes(self):
        self.panel('look (choice "a" ["a" "b" "c"]) size (xy 0.0 0.0 :min -9.0 :max 9.0) free (slider 0.5 0.0 9.0 :clamp false)', "1.0")
        self.ok("send")
        box = self.op("box")
        box.par.Look.val, box.par.Sizex.val, box.par.Free.val = "c", 8.0, 8.0
        # Wider or unclamped lists take nothing away.
        self.panel('look (choice "a" ["c" "a" "d"]) size (xy 0.0 0.0 :min -99.0 :max 99.0) free (slider 0.5 0.0 1.0 :clamp false)', "1.0")
        self.ok("send")
        self.settled()
        self.assertEqual((box.par.Look.val, box.par.Sizex.val, box.par.Free.val), ("c", 8.0, 8.0))
        self.panel('look (choice "a" ["a" "b"]) size (xy 0.0 0.0 :min -1.0 :max 1.0) free (slider 0.5 0.0 1.0 :clamp false)', "1.0")
        self.yes("reset:main/box/@#Look", "reset:main/box/@#Sizex")
        self.assertEqual((box.par.Look.val, box.par.Sizex.val, box.par.Free.val), ("a", 0.0, 8.0))

    def test_pages_of_a_person_stay(self):
        self.panel(':page "Sound" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        box = self.op("box")
        box.appendCustomPage("Empty")
        box.appendCustomPage("Look").appendFloat("Mine")
        self.panel(':page "Look" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        self.panel(':page "Empty" gain (slider 0.5 0.0 1.0)', "gain")
        self.ok("send")
        self.source('(let [box (component (let [a (td/constantCHOP :id "a" :const0value 1.0)] a))] (outputs :v box))')
        self.ok("send")
        self.settled()
        self.assertEqual((sorted(p.name for p in box.customPages), [p.name for p in box.customPars]), (["Empty", "Look"], ["Mine"]))

    def test_an_approval_belongs_to_what_was_seen(self):
        """A person who moves a control between the plan and the write is asked again."""
        self.panel("speed (slider 0.5 0.0 2.0) size (slider 0.5 0.0 2.0)")
        self.ok("send")
        self.panel("speed (slider 0.5 0.0 2.0)")
        self.plan()
        self.op("box").par.Size.val = 2.0
        self.fails(3, "delete:main/box/@#Size", *self.apply_args())
        self.assertEqual(self.op("box").par.Size.val, 2.0)

    # ---- channel exports

    def exported(self, name):
        """A CHOP drives the parameter by an export, as TouchDesigner shows it: the parameter only knows who does it."""
        p = self.op("box").par[name]
        by = td.op("/project1").op("driver") or td.op("/project1").create("constantCHOP", "driver")
        p.mode = fake_td.ParMode.EXPORT
        p.__dict__.update(exportOP=by, exportSource=types.SimpleNamespace(index=0))
        return p

    def untouched(self, p, writes):
        """The parameter is the same object with the same export, and nothing was written."""
        self.assertTrue(p.valid and self.op("box").par[p.name] is p)
        self.assertEqual((p.mode, p.exportOP.name, self.writes()), (fake_td.ParMode.EXPORT, "driver", writes))

    def test_an_export_is_never_lost_when_a_control_is_made_again(self):
        xy, xyz, use = "pos (xy 1.0 2.0)", "pos (xyz 1.0 2.0 3.0)", "1.0"
        changes = {
            "contraction": (xyz, xy, "Posx"),
            "expansion": (xy, xyz, "Posy"),
            "four to two": ("pos (xyzw 1.0 2.0 3.0 4.0)", xy, "Posy"),
            "a group to one number": (xyz, "posx (slider 0.5 0.0 1.0)", "Posx"),
            "one number to a group": ("posx (slider 0.5 0.0 1.0)", xy, "Posx"),
            "another style": ("speed (slider 0.5 0.0 8.0)", "speed (slider 1 0 8)", "Speed"),
            "a switch": ("speed (slider 0.5 0.0 8.0)", "speed (toggle true)", "Speed"),
        }
        for what, (old, new, name) in changes.items():
            with self.subTest(what=what):
                self.panel(old, use)
                self.approve_all()
                self.settled()
                p, names = self.exported(name), [x.name for x in self.op("box").customPars]
                self.settled()
                self.panel(new, use)
                n = self.writes()
                for command in ("plan", "send"):
                    v = self.fails(3, "export", command)
                    self.assertIn(name, json.dumps(v))
                # An approval does not help: nobody but the CHOP can give the export back.
                self.fails(3, "export", "send", "--approve", "reset:main/box/@#" + name)
                self.untouched(p, n)
                self.assertEqual([x.name for x in self.op("box").customPars], names)
                self.panel(old, use)
                self.settled()
                # The person takes the export off; then the change goes through.
                p.reset()
                self.panel(new, use)
                self.approve_all()
                self.settled()

    def test_an_export_stays_where_the_parameter_stays(self):
        self.panel("pos (xyz 1.0 2.0 3.0 :min -9.0 :max 9.0) speed (slider 0.5 0.0 2.0)", "1.0")
        self.ok("send")
        ps = [self.exported("Posy"), self.exported("Speed")]
        # Another range, label, page and order, and a control beside it.
        self.panel(':page "Look" speed (slider 0.7 0.0 0.1 :clamp false :label "Pace") pos (xyz 0.0 0.0 0.0 :min 1.0 :max 2.0) more (toggle true)', "1.0")
        self.ok("send")
        self.settled()
        for p in ps:
            self.untouched(p, self.writes())
        self.assertEqual((ps[1].label, ps[1].page.name, self.op("box").par.Posx.val), ("Pace", "Look", 0.0))

    def test_removing_an_exported_parameter_needs_a_yes(self):
        self.panel("pos (xyz 1.0 2.0 3.0) tap (hold)", "1.0")
        self.ok("send")
        box = self.op("box")
        box.par.Posx.val = 5.0
        self.exported("Posz"), self.exported("Tap")
        self.panel("pos (xy 1.0 2.0)", "1.0")
        self.yes("delete:main/box/@#Posz", "delete:main/box/@#Tap")
        self.assertEqual(([p.name for p in box.customPars], box.par.Posx.val), (["Posx", "Posy"], 5.0))

    def test_an_export_that_appears_after_the_plan_stops_the_request(self):
        self.panel("pos (xyz 1.0 2.0 3.0)", "1.0")
        self.ok("send")
        self.panel("pos (xy 1.0 2.0)", "1.0")
        self.plan()
        p, n = self.exported("Posx"), self.writes()
        self.fails(3, "export", *self.apply_args())
        self.untouched(p, n)
        self.assertEqual([x.name for x in self.op("box").customPars], ["Posx", "Posy", "Posz"])
        # The write itself looks again, before it removes the first parameter.
        host = self.runtime.host
        text = json.dumps([{"kind": "xy", "name": "Pos", "label": "Pos", "default": [1.0, 2.0]}])
        with self.assertRaisesRegex(Exception, "export"):
            panel.set_controls(host, self.op("box"), text, "box")
        self.untouched(p, n)
        p.reset()
        self.ok("send")
        self.settled()

    # ---- limits

    def test_a_limit_of_zero_is_a_limit(self):
        wide, wide_int = "(slider 0.5 -9.0 9.0)", "(slider 1 -9 9)"
        pair = "(xy 0.5 0.5 :min -9.0 :max 9.0)"
        rows = [
            # old control, value by hand, new control, whether the value is lost
            (wide, -1.0, "(slider 0.5 0.0 2.0)", True),
            (wide, 1.0, "(slider -0.5 -2.0 0.0)", True),
            (wide, 0.0, "(slider 0.5 0.0 2.0)", False),
            (wide, 0.0, "(slider -0.5 -2.0 0.0)", False),
            (wide, 1.5, "(slider 0.5 0.0 2.0)", False),
            (wide, -1.5, "(slider -0.5 -2.0 0.0)", False),
            (wide_int, -4, "(slider 3 0 8)", True),
            (wide_int, 4, "(slider -3 -8 0)", True),
            (wide_int, 4, "(slider 3 0 8)", False),
            # Limits that are not zero.
            (wide, -3.0, "(slider -0.5 -2.0 -0.25)", True),
            (wide, 0.0, "(slider -0.5 -2.0 -0.25)", True),
            (wide, 0.0, "(slider 0.5 0.25 2.0)", True),
            (wide, -1.0, "(slider -0.5 -2.0 -0.25)", False),
            # Only the look of the slider.
            (wide, -1.0, "(slider 0.5 0.0 2.0 :clamp false)", False),
            (wide, 1.0, "(slider -0.5 -2.0 0.0 :clamp false)", False),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0 :max 2.0)", True),
            (pair, 1.0, "(xy -0.5 -0.5 :min -2.0 :max 0.0)", True),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0)", True),
            (pair, 1.0, "(xy 0.5 0.5 :min 0.0)", False),
            (pair, -1.0, "(xy 0.5 0.5 :min 0.0 :max 2.0 :clamp false)", False),
        ]
        for old, value, new, lost in rows:
            with self.subTest(value=value, new=new):
                name = "Sizex" if "xy" in old else "Size"
                self.panel("size " + old, "1.0")
                self.approve_all()
                p = self.op("box").par[name]
                p.val = value
                self.panel("size " + new, "1.0")
                if lost:
                    self.yes("reset:main/box/@#" + name)
                    self.assertEqual(p.val, p.default)
                else:
                    self.ok("send")
                    self.settled()
                    self.assertEqual(p.val, value)
                self.assertTrue(p.valid)

    def test_a_value_below_a_limit_of_zero_after_the_plan_stops_the_request(self):
        self.panel("size (slider 0.5 -9.0 9.0)", "1.0")
        self.ok("send")
        self.panel("size (slider 0.5 0.0 9.0)", "1.0")
        self.plan()
        p = self.op("box").par.Size
        p.val, n = -1.0, self.writes()
        self.fails(3, "reset:main/box/@#Size", *self.apply_args())
        self.assertEqual((p.val, p.normMin, self.writes()), (-1.0, -9.0, n))


if __name__ == "__main__":
    unittest.main()
