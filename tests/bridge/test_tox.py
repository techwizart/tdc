"""Components from .tox files, from the file to a new version of it. The files are stand-ins: see `fake_td.tox`."""
import base64
import hashlib
import json
import os
import unittest

from rig import Rig, approving, fake_td, td

FILE = "parts/pulse.tox"


def pulse(custom=None, gain=2.0, more=(), **k):
    """One input, one output, some parameters, and a parameter of its class that the file itself changed."""
    rows = custom or [
        ("Pulse", "Float", "Speed", {"default": 1.0, "max": 8.0}), ("Pulse", "Float", "Depth", {"default": 0.5}),
        ("Pulse", "Menu", "Shape", {"default": "sine", "menuNames": ["sine", "saw"]}), ("Pulse", "Pulse", "Reset", {}), ("Pulse", "Str", "Note", {"val": "from the file"}),
    ]  # fmt: skip
    kids = [
        {"name": "in1", "type": "inCHOP"}, {"name": "gain", "type": "mathCHOP", "pars": {"gain": gain}, "wires": ["in1"]},
        {"name": "out1", "type": "outCHOP", "wires": ["gain"]}, *more,
    ]  # fmt: skip
    return fake_td.tox("pulse", custom=rows, kids=kids, pars={"parentshortcut": "Pulse"}, **k)


class Files(Rig):
    example = "tox"

    def setUp(self):
        td.loaded.clear()
        super().setUp()
        self.edit_file("tdl.toml", 'root = "/project1/tox"', 'root = "/project1/tdl_sandbox"')

    def put(self, data, name=FILE):
        with open(os.path.join(self.dir, name), "wb") as f:
            f.write(data)
        self.sha = hashlib.sha256(data).hexdigest()
        return "load:%s#%s" % (name, self.sha)

    def learn(self, data, *more):
        token = self.put(data)
        return self.ok("schema", "learn", FILE, "--approve", token, *more), token

    def sent(self, *extra):
        """Learns, sends, forgets what was loaded so far."""
        _, token = self.learn(pulse())
        self.ok("send", "--approve", token, *extra)
        self.settled()
        td.loaded.clear()
        return token

    def approve(self, *tokens):
        """Sends, after checking that exactly these approvals are asked for and nothing happened before."""
        writes, loaded = self.writes(), list(td.loaded)
        v = self.fails(3, tokens[0], "send")
        self.assertEqual((sorted(v["approvals_missing"]), self.writes(), td.loaded), (sorted(tokens), writes, loaded))
        v = self.ok("send", *approving(tokens))
        self.settled()
        return v

    def test_code_is_never_approved_in_advance(self):
        self.approve_in_advance("delete", "state")
        self.sent()
        _, token = self.learn(pulse(gain=3.0))
        td.loaded.clear()
        writes, state = self.writes(), ["state:main/fast", "state:main/slow"]
        v = self.fails(3, token, "send")
        self.assertEqual((v["approvals_missing"], v["approved_by_project"], v["sent"]), ([token], state, False))
        self.assertNotIn("state:main", v["next"].split("tdl send", 1)[1])
        self.assertEqual((self.writes(), td.loaded), (writes, []), "nothing was sent")
        self.assertEqual(self.ok("send", "--approve", token)["approved_by_project"], state)
        self.settled()

    # ---- learning

    def test_a_file_is_learned_once_and_then_needs_no_touchdesigner(self):
        token = self.put(pulse())
        self.fails(1, "E301", "check")
        v = self.fails(3, "E731", "schema", "learn", FILE)
        self.assertIn(token, json.dumps(v))
        self.fails(3, "E731", "schema", "learn", FILE, "--approve", "load:%s#%s" % (FILE, "0" * 64))
        self.assertEqual((td.loaded, self.runtime.host.files), ([], {}))
        v = self.ok("schema", "learn", FILE, "--approve", token)
        self.assertEqual((v["component"], v["class"], v["inputs"], v["outputs"]), ("pulseCOMP", "baseCOMP", ["CHOP"], ["CHOP"]))
        self.assertEqual(v["parameters"], ["Depth", "Note", "Reset", "Shape", "Speed"])
        # Only in the place for experiments, and nothing of it is left.
        self.assertEqual((td.loaded, td.op("/tdl_bridge/probe").children, self.op()), ([("/tdl_bridge/probe", "pulse")], [], None))
        self.runtime.close()
        self.assertTrue(self.ok("check", frames=False)["can_be_sent"])
        self.ok("build", frames=False)
        self.edit_file("src/main.tdl", ":Speed 0.5", ':Speed "fast"')
        self.fails(1, "E210", "check", frames=False)

    def test_names_policy_and_other_files(self):
        token = self.put(pulse())
        self.fails(2, "E801", "schema", "learn", FILE, "--as", "base", "--approve", token)
        self.assertEqual(self.ok("schema", "learn", FILE, "--as", "beat", "--approve", token)["component"], "beatCOMP")
        self.fails(2, "is beatCOMP already", "schema", "learn", FILE, "--as", "other", "--approve", token)
        self.fails(1, "E104", "schema", "learn", "parts/nothing.tox")
        self.fails(1, "E610", "schema", "learn", "../pulse.tox")
        bad = self.put(b"no component", "parts/bad.tox")
        self.fails(2, "cannot load the file", "schema", "learn", "parts/bad.tox", "--approve", bad)
        with open(os.path.join(self.dir, "tdl.toml"), "a", encoding="utf-8") as f:
            f.write('\n[policy]\nlevel = "references"\n')
        td.loaded.clear()
        self.fails(1, "E610", "schema", "learn", FILE, "--approve", token)
        self.assertEqual(td.loaded, [])

    def test_a_file_that_is_too_large_is_refused_before_it_is_sent(self):
        self.runtime.settings.limits["body_bytes"] = 70000
        token = self.put(pulse(text="x" * 9000))
        self.fails(4, "the bridge takes at most", "schema", "learn", FILE, "--approve", token)
        self.assertEqual(self.runtime.host.files, {})

    # ---- use

    def test_a_control_of_the_component_around_it_drives_a_file(self):
        _, token = self.learn(pulse())
        self.source("""(let [level (td/constantCHOP :id "level")
              deck (component [rate (slider 0.5 0.0 2.0)] (let [p (td/pulseCOMP :id "p" :inputs [level] :Speed rate :Depth 0.25)] p))]
          (outputs :d deck))""")
        self.ok("send", "--approve", token)
        self.settled()
        self.assertEqual((self.op("deck/p").par.Speed.expr, self.op("deck/p").par.Depth.val), ("parent().par.Rate", 0.25))
        # What a person sets in the file's own interface stays theirs.
        self.op("deck/p").par.Shape.val = "saw"
        self.op("deck").par.Rate.val = 1.5
        self.ok("send")
        self.settled()
        self.assertEqual((self.op("deck/p").par.Shape.val, self.op("deck").par.Rate.val), ("saw", 1.5))

    def test_two_components_from_one_file(self):
        _, token = self.learn(pulse())
        td.loaded.clear()
        # One yes for the file, however many components it gives.
        self.approve(token)
        slow, fast = self.op("slow"), self.op("fast")
        self.assertEqual((slow.par.Speed.val, fast.par.Speed.val, fast.par.Depth.val, slow.par.Note.val), (0.5, 4.0, 0.2, "from the file"))
        self.assertEqual([[w[0].name for w in o._row()] for o in (slow, fast, self.op("both"))], [["level"], ["level"], ["slow", "fast"]])
        self.assertEqual(slow._edge("out")[0]._value(), 2.0)
        # A third one is no new decision.
        self.edit_file("src/main.tdl", "        both", '        third (td/pulseCOMP :id "third" :inputs [fast])\n        both')
        self.edit_file("src/main.tdl", "[slow fast]", "[slow third]")
        self.ok("send")
        self.assertEqual((self.op("third").par.Speed.val, self.op("slow").id), (1.0, slow.id))
        self.settled()
        td.reopen()
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.settled()

    def test_the_bridge_itself_refuses_a_file_without_a_yes_or_with_another_hash(self):
        _, token = self.learn(pulse())
        td.loaded.clear()
        self.plan("--approve", token)
        with open(self.change, encoding="utf-8") as f:
            c = json.load(f)
        from bridge import canon

        host, plan = self.runtime.host, c["plan"]
        for drop in ("approvals", "approvals_required"):
            plan[drop] = []
        a = {"protocol": "tdl.host/2", "request_id": "r1", "plan_hash": canon.digest(plan), "plan": plan}
        a.update({k: plan[k] for k in ("session", "project", "root", "target", "base_revision")})
        r = self.runtime.applier.run(a)
        self.assertEqual((r["outcome"], r["code"], token in r["message"], td.loaded, self.op()), ("refused", "E731", True, [], None))
        # A file that is not the one that was approved does not even arrive.
        with self.assertRaisesRegex(Exception, "hash"):
            self.runtime._asset({"session": host.session, "sha256": self.sha, "data": base64.b64encode(b"other").decode()})
        host.files.looks.clear()
        host.files[self.sha] = pulse(gain=9.0)
        with self.assertRaisesRegex(Exception, "hash that was approved"):
            host.probe_tox(self.sha)
        self.assertEqual(td.loaded, [])

    def test_a_changed_file_has_to_be_learned_again(self):
        token = self.sent()
        self.put(pulse(gain=3.0))
        for command in ("check", "send"):
            v = self.fails(4, "tdl schema learn parts/pulse.tox", command)
            self.assertIn("E401", json.dumps(v))
        self.assertEqual(td.loaded, [])
        # Without the file the program still compiles, and nothing has to be sent.
        os.remove(os.path.join(self.dir, FILE))
        self.ok("check")
        self.settled()
        self.edit_file("src/main.tdl", "        both", '        third (td/pulseCOMP :id "third" :inputs [level])\n        both')
        self.edit_file("src/main.tdl", "[slow fast]", "[slow third]")
        self.fails(1, "E104", "send", "--approve", "delete:main/fast")
        self.assertEqual((self.op("fast").valid, token.startswith("load:")), (True, True))

    def test_what_happens_inside_is_nobodys_business(self):
        self.sent()
        o = self.op("slow")
        o.op("gain").par.gain.val = 7.0
        extra = o.create("nullCHOP", "mine")
        self.settled()
        self.edit_file("src/main.tdl", ":Speed 0.5", ":Speed 0.75")
        p = self.plan()
        self.assertEqual([(x["kind"], x["id"], x["field"]) for x in p["operations"]], [("SetParam", "main/slow", "Speed")])
        self.sync("--approve", "state:main/slow")
        self.assertEqual((o.op("gain").par.gain.val, extra.valid, o.par.Speed.val), (7.0, True, 0.75))
        # Who deletes the component is told that something of a person goes with it.
        self.edit_file("src/main.tdl", "[slow fast]", "[fast]")
        self.edit_file("src/main.tdl", ' slow (td/pulseCOMP :id "slow" :inputs [level] :Speed 0.75)\n       ', "")
        v = self.fails(3, "delete:main/slow", "send")
        self.assertIn("added or removed operators inside slow", json.dumps(v["notes"]))
        self.ok("send", *approving(v["approvals_missing"]))
        self.assertEqual((o.valid, self.op("fast").valid), (False, True))

    # ---- another version

    def test_an_upgrade_keeps_values_wires_and_names(self):
        self.sent()
        slow = self.op("slow")
        slow.par.Depth.val = 0.9
        slow.par.Shape.val = "saw"
        slow.par.parentshortcut.val = "Mine"
        slow.par.Reset.expr = "me.time.frame % 60 == 0"
        slow.color, slow.nodeX, slow.comment, slow.viewer = (1.0, 0.0, 0.0), 777, "do not touch", True
        reader = self.op().create("nullCHOP", "by_hand")
        reader.inputConnectors[0].connect(slow.outputConnectors[0])
        old = {n: self.op(n).id for n in ("slow", "fast", "both", "level")}
        rows = [
            ("Pulse", "Float", "Speed", {"default": 3.0, "max": 8.0}), ("Pulse", "Float", "Depth", {"default": 0.1}),
            ("Pulse", "Menu", "Shape", {"default": "sine", "menuNames": ["sine", "saw", "square"]}), ("Pulse", "Str", "Note", {"val": "second version"}),
            ("New", "Toggle", "Smooth", {}), ("Pulse", "Pulse", "Reset", {}), ("New", "Pulse", "Tap", {}),
        ]  # fmt: skip
        v, token = self.learn(pulse(rows, gain=5.0))
        self.assertEqual(v["changes"], {"added": ["Smooth", "Tap"], "another_kind": [], "removed": []})
        td.loaded.clear()
        v = self.approve(token, "state:main/slow", "state:main/fast")
        self.assertIn("new parameters: Smooth, Tap. Values", json.dumps(v["notes"]))
        slow, fast = self.op("slow"), self.op("fast")
        self.assertEqual((slow.par.Speed.val, slow.par.Depth.val, slow.par.Shape.val, fast.par.Speed.val, fast.par.Depth.val), (0.5, 0.9, "saw", 4.0, 0.2))
        self.assertEqual((slow.par.parentshortcut.val, fast.par.parentshortcut.val), ("Mine", "Pulse"))
        self.assertEqual((slow.color, slow.nodeX, slow.comment, slow.viewer), ((1.0, 0.0, 0.0), 777, "do not touch", True))
        self.assertEqual((slow.par.Reset.expr, slow.par.Reset.mode.name, fast.par.Reset.mode.name), ("me.time.frame % 60 == 0", "EXPRESSION", "CONSTANT"))
        # A value that the file gave and nobody moved comes from the new file.
        self.assertEqual((slow.par.Note.val, slow.par.Smooth.val, slow.op("gain").par.gain.val), ("second version", False, 5.0))
        self.assertEqual([[w[0].name for w in o._row()] for o in (slow, self.op("both"), reader)], [["level"], ["slow", "fast"], ["slow"]])
        new = {n: self.op(n).id for n in old}
        self.assertEqual(([n for n in old if new[n] != old[n]], len(self.inside())), (["slow", "fast"], 5))
        # The same file under a new path moves nothing.
        os.rename(os.path.join(self.dir, FILE), os.path.join(self.dir, "parts/other.tox"))
        self.edit_file("custom-operators.json", FILE, "parts/other.tox")
        td.loaded.clear()
        self.ok("send")
        self.settled()
        self.assertEqual((td.loaded, {n: self.op(n).id for n in old}), ([], new))

    def test_whoever_names_the_component_still_finds_it(self):
        self.edit_file("src/main.tdl", "        both", '        watch (td/infoCHOP :id "watch" :op (ref slow))\n        both')
        self.edit_file("src/main.tdl", "(outputs :both both)", "(outputs :both both :watch watch)")
        _, token = self.learn(pulse())
        self.ok("send", "--approve", token)
        self.settled()
        far, near = td.op("/project1").create("infoCHOP", "far"), self.op().create("infoCHOP", "near")
        far.par.op.val, near.par.op.val = "tdl_sandbox/slow", "slow"
        td.hooks["forget"] = True
        _, token = self.learn(pulse(gain=3.0))
        self.approve(token, "state:main/slow", "state:main/fast")
        self.assertEqual([o.par.op.val for o in (far, near, self.op("watch"))], ["tdl_sandbox/slow", "slow", "slow"])

    def test_parameters_that_go_or_change_ask_if_somebody_would_lose_something(self):
        self.sent()
        self.op("slow").par.Depth.val = 0.9
        self.op("slow").par.Note.val = "mine"
        self.op("fast").par.Shape.val = "saw"
        user = td.op("/project1").create("constantCHOP", "outside")
        user.par.const0value.expr = "op('tdl_sandbox/fast').par.Note"
        self.edit_file("src/main.tdl", " :Depth 0.2", "")
        rows = [("Pulse", "Float", "Speed", {"default": 1.0}), ("Pulse", "Toggle", "Depth", {}), ("Pulse", "Menu", "Shape", {"default": "sine", "menuNames": ["sine", "wave"]})]
        _, token = self.learn(pulse(rows))
        self.approve(token, "state:main/slow", "state:main/fast", "reset:main/slow#Depth", "reset:main/fast#Depth", "reset:main/fast#Shape",
                     "delete:main/slow#Note", "delete:main/fast#Note")  # fmt: skip
        self.assertEqual((self.op("slow").par.Depth.val, self.op("fast").par.Shape.val, self.op("slow").par["Note"]), (False, "sine", None))

    def test_the_program_has_to_follow_the_interface_first(self):
        self.sent()
        self.learn(pulse([("Pulse", "Float", "Speed", {"default": 1.0})]))
        self.fails(1, "has no parameter `Depth`", "check")

    def test_what_cannot_be_carried_over_is_refused(self):
        self.sent()
        mine = self.op("slow").appendCustomPage("Mine")
        mine.appendFloat("Own")
        self.op("slow").par.Own.val = 0.3
        _, token = self.learn(pulse(gain=3.0))
        self.fails(3, "custom_parameters", "send", "--approve", token, "--approve", "state:main/slow", "--approve", "state:main/fast")
        self.assertEqual(self.op("slow").par.Own.val, 0.3)
        self.op("slow").par.Own.destroy()
        reader = self.op().create("nullCHOP", "by_hand")
        reader.inputConnectors[0].connect(self.op("fast").outputConnectors[0])
        self.edit_file("src/main.tdl", "[slow fast]", "[level]")
        kids = [{"name": "in1", "type": "inCHOP"}, {"name": "out1", "type": "outTOP"}]
        rows = [("Pulse", "Float", "Speed", {"default": 1.0}), ("Pulse", "Float", "Depth", {"default": 0.5})]
        _, token = self.learn(fake_td.tox("pulse", custom=rows, kids=kids))
        self.fails(3, "by_hand reads output 0 of fast", "send", "--approve", token, "--approve", "state:main/slow", "--approve", "state:main/fast", "--approve", "state:main/both",
                   *[x for n in ("slow", "fast") for k in ("Note", "Shape") for x in ("--approve", "delete:main/%s#%s" % (n, k))])  # fmt: skip
        self.assertEqual([w[0].name for w in reader._row()], ["fast"])

    def test_a_failed_upgrade_leaves_the_old_component(self):
        self.sent()
        slow, fast = self.op("slow"), self.op("fast")
        slow.par.Depth.val = 0.9
        ids = (slow.id, fast.id)
        # It loads in the place for experiments and stops in the project.
        _, token = self.learn(pulse(gain=3.0, fails=True))
        yes = self.upgrade(token)
        self.fails(5, "E721", "send", *yes)
        self.assertEqual((self.op("slow").id, self.op("fast").id, slow.par.Depth.val), (*ids, 0.9))
        self.assertEqual([[w[0].name for w in o._row()] for o in (slow, self.op("both"))], [["level"], ["slow", "fast"]])
        self.assertEqual(sorted(o.name for o in self.inside()), ["both", "fast", "level", "slow"])
        # The last wire fails: everything that was moved goes back.
        _, token = self.learn(pulse(gain=4.0))

        def broken(source, target):
            if source.owner.name == "both" and target.owner.id not in ids:
                raise RuntimeError("no")

        td.hooks["connect"] = broken
        yes = self.upgrade(token)
        self.fails(5, "E721", "send", *yes)
        td.hooks.clear()
        self.assertEqual((self.op("slow").id, self.op("fast").id), ids)
        self.assertEqual([[w[0].name for w in o._row()] for o in (slow, self.op("both"))], [["level"], ["slow", "fast"]])
        self.assertEqual(sorted(o.name for o in self.inside()), ["both", "fast", "level", "slow"])
        self.ok("send", *yes)
        self.settled()

    def upgrade(self, *tokens):
        """The arguments that send a new version of both components."""
        return approving((*tokens, "state:main/slow", "state:main/fast"))

    USUAL = [("Pulse", "Float", "Speed", {"default": 1.0}), ("Pulse", "Menu", "Shape", {"default": "sine", "menuNames": ["sine", "saw"]}), ("Pulse", "Str", "Note", {"val": "x"})]

    def test_a_value_stays_when_only_the_look_of_its_parameter_changes(self):
        rows = [*self.USUAL, ("Pulse", "Float", "Depth", {}), ("Pulse", "Float", "Posx", {}), ("Pulse", "Int", "Count", {}), ("Pulse", "Str", "Path", {})]
        _, token = self.learn(pulse(rows))
        self.ok("send", "--approve", token)
        o = self.op("slow")
        o.par.Posx.val, o.par.Count.val, o.par.Path.val = 0.7, 5, "a.png"
        rows = [*self.USUAL, ("Pulse", "Float", "Depth", {}), ("Pulse", "XYZ", "Pos", {}), ("Pulse", "Float", "Count", {}), ("Pulse", "File", "Path", {})]
        _, token = self.learn(pulse(rows))
        self.approve(token, "state:main/slow", "state:main/fast")
        o = self.op("slow")
        self.assertEqual((o.par.Posx.val, o.par.Posx.style, o.par.Count.val, o.par.Path.val), (0.7, "XYZW", 5.0, "a.png"))

    def test_values_that_do_not_fit_are_known_before_anything_is_written(self):
        self.sent()
        slow, fast = self.op("slow"), self.op("fast")
        slow.par.Depth.val, slow.par.Speed.val = 0.9, 0.5
        rows = [*self.USUAL, ("Pulse", "Float", "Depth", {"max": 0.5, "clampMax": True})]
        _, token = self.learn(pulse(rows))
        # Beyond the new limit.
        self.approve(token, "state:main/slow", "state:main/fast", "reset:main/slow#Depth")
        self.assertEqual((self.op("slow").par.Depth.val, self.op("fast").par.Depth.val), (0.0, 0.2))
        # A value of the program that no change touches, but that the new menu does not have.
        self.edit_file("src/main.tdl", ":Speed 0.5", ':Speed 0.5 :Shape "saw"')
        self.ok("send", "--approve", "state:main/slow")
        rows = [("Pulse", "Float", "Speed", {}), ("Pulse", "Menu", "Shape", {"default": "sine", "menuNames": ["sine"]}), *self.USUAL[2:], ("Pulse", "Float", "Depth", {})]
        _, token = self.learn(pulse(rows))
        ids, writes = [self.op(n).id for n in ("slow", "fast")], self.writes()
        self.fails(1, "slow.Shape does not take the value 'saw'", "send", *self.upgrade(token))
        self.edit_file("src/main.tdl", ' :Shape "saw"', "")
        rows[0] = ("Pulse", "Float", "Speed", {"max": 2.0, "clampMax": True})
        _, token = self.learn(pulse(rows))
        self.fails(1, "fast.Speed does not take the value 4", "send", *self.upgrade(token, "reset:main/slow#Shape"))
        self.assertEqual([self.op(n).id for n in ("slow", "fast")], ids)
        self.assertEqual(self.writes(), writes)
        self.assertTrue(slow is not None and fast is not None)

    def test_an_export_is_refused_before_anything_is_written(self):
        self.sent()
        slow = self.op("slow")
        slow.par.Depth.mode = fake_td.ParMode.EXPORT
        slow.par.Depth.__dict__["exportOP"] = self.op("level")
        _, token = self.learn(pulse(gain=3.0))
        writes = self.writes()
        self.fails(3, "slow.Depth is driven by a channel export", "send", *self.upgrade(token))
        self.assertEqual((self.op("slow").id, self.writes()), (slow.id, writes))
        slow.par.Depth.reset()
        slow.par.parentshortcut.mode = fake_td.ParMode.EXPORT
        self.fails(3, "slow.parentshortcut is driven by a channel export", "send", *self.upgrade(token))
        self.assertEqual((self.op("slow").id, self.writes()), (slow.id, writes))

    def test_after_half_an_upgrade_the_way_on_is_said_and_works(self):
        self.sent()
        self.op("slow").par.Depth.val = 0.9
        old = {n: self.op(n).id for n in ("slow", "fast")}
        _, token = self.learn(pulse(gain=3.0))
        seen = []

        def broken(source, target):
            if source.owner.name == "both" and target.owner.id not in old.values():
                seen.append(target.owner.id)
                if len(set(seen)) == 2:
                    raise RuntimeError("no")

        td.hooks["connect"] = broken
        v = self.fails(5, "E721", "send", *self.upgrade(token))
        td.hooks.clear()
        done = [n for n in old if self.op(n).id != old[n]]
        self.assertEqual(len(done), 1)
        command = "tdl sync adopt --confirm-session %s --replaced 'main/%s'" % (self.runtime.host.session, done[0])
        self.assertIn(command, json.dumps(v))
        self.assertIn(command, self.fails(3, "E712", "send")["next"])
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session, "--replaced", "main/" + done[0])
        rest = next(n for n in old if n not in done)
        self.ok("send", "--approve", token, "--approve", "state:main/" + rest)
        self.settled()
        self.assertEqual((self.op("slow").par.Depth.val, self.op("slow").op("gain").par.gain.val, self.op("fast").op("gain").par.gain.val), (0.9, 3.0, 3.0))
        self.assertEqual([w[0].name for w in self.op("both")._row()], ["slow", "fast"])

    def test_files_for_a_change_are_all_there_or_nothing_starts(self):
        _, token = self.learn(pulse())
        host, limits = self.runtime.host, self.runtime.settings.limits
        limits["files_bytes"] = 100
        self.fails(4, "at most 0 MB at once", "send", "--approve", token)
        limits["files_bytes"], limits["files"] = 1 << 20, 0
        self.fails(4, "takes at most 0 at once", "send", "--approve", token)
        self.assertEqual(self.op(), None)
        limits["files"] = 2
        host.files.clear()
        keep = lambda k: host.keep(k, b"x", limits)  # noqa: E731
        keep("a"), keep("b"), keep("b")
        # Both may still be waited for.
        with self.assertRaisesRegex(Exception, "holds 2 files"):
            keep("c")
        self.assertEqual(sorted(host.files), ["a", "b"])
        host.release("b")
        keep("c")
        self.assertEqual(sorted(host.files), ["a", "c"])
        host.files.since["a"] -= 700
        keep("d")
        self.assertEqual(sorted(host.files), ["c", "d"])
        limits["files"] = 64
        # One that is not there any more stops the request before the first change.
        whole = host.keep
        host.keep = lambda *a: None
        self.fails(4, "does not have parts/pulse.tox any more", "send", "--approve", token)
        self.assertEqual(self.op(), None)
        host.keep = whole
        self.ok("send", "--approve", token)
        self.settled()

    def test_in_a_project_too_large_to_search_every_loss_is_asked_for(self):
        self.sent()
        _, token = self.learn(pulse([("Pulse", "Float", "Speed", {"default": 1.0}), ("Pulse", "Float", "Depth", {"default": 0.5}), ("Pulse", "Toggle", "Note", {})]))
        self.runtime.settings.limits["scan_operators"] = 2
        lost = [w % n for n in ("slow", "fast") for w in ("delete:main/%s#Shape", "delete:main/%s#Reset", "reset:main/%s#Note")]
        v = self.fails(3, "too large to search", "send")
        self.assertEqual(sorted(v["approvals_missing"]), sorted([token, "state:main/slow", "state:main/fast", *lost]))

    def test_the_inside_of_a_component_is_no_reader(self):
        kids = [{"name": "in1", "type": "inCHOP"}, {"name": "gain", "type": "mathCHOP", "wires": ["in1"]}, {"name": "out1", "type": "outCHOP", "wires": ["gain"]}]
        rows = [*self.USUAL, ("Pulse", "Float", "Depth", {})]
        _, token = self.learn(fake_td.tox("pulse", custom=rows, kids=kids))
        self.ok("send", "--approve", token)
        for n in ("slow", "fast"):
            self.op(n).op("gain").par.gain.expr = "parent().par.Note"
        _, token = self.learn(fake_td.tox("pulse", custom=[r for r in rows if r[2] != "Note"], kids=kids))
        self.approve(token, "state:main/slow", "state:main/fast")

    def test_what_appears_inside_after_planning_stops_the_request(self):
        self.sent()
        slow = self.op("slow")
        _, token = self.learn(pulse(gain=3.0))
        self.plan(*self.upgrade(token))
        args = self.apply_args()
        mine = slow.create("nullCHOP", "mine")
        self.runtime.host.keep(self.sha, pulse(gain=3.0), self.runtime.settings.limits)
        self.fails(3, "E710", *args)
        self.assertTrue(mine.valid and self.op("slow").id == slow.id)
        v = self.fails(3, "state:main/slow", "send")
        self.assertIn("somebody added inside", json.dumps(v["notes"]))
        self.assertIn("what somebody changed there", json.dumps(v["notes"]))

    def test_a_copy_of_a_managed_operator_keeps_its_wire(self):
        self.sent()
        copy = td.duplicate(self.op("both"), "both2")
        self.assertEqual([w[0].name for w in copy._row()], ["slow", "fast"])
        _, token = self.learn(pulse(gain=3.0))
        self.ok("send", *self.upgrade(token))
        self.assertEqual([w[0].id for w in copy._row()], [self.op("slow").id, self.op("fast").id])
        self.edit_file("src/main.tdl", "[slow fast]", "[level]")
        kids = [{"name": "in1", "type": "inCHOP"}, {"name": "out1", "type": "outTOP"}]
        _, token = self.learn(fake_td.tox("pulse", custom=[*self.USUAL, ("Pulse", "Float", "Depth", {}), ("Pulse", "Pulse", "Reset", {})], kids=kids))
        self.fails(3, "both2 reads output 0", "send", *self.upgrade(token, "state:main/both"))
        self.assertEqual([w[0].name for w in copy._row()], ["slow", "fast"])

    def test_an_override_gives_no_other_file(self):
        self.sent()
        state = [os.path.join(p, n) for p, _, names in os.walk(self.dir) for n in names if n == "base.json"]
        self.assertEqual(len(state), 1)
        os.remove(state[0])
        self.op().destroy()
        os.makedirs(os.path.join(self.dir, "overrides"), exist_ok=True)
        other = json.dumps({"base": "baseCOMP", "path": "other.tox", "sha256": "1" * 64})
        with open(os.path.join(self.dir, "overrides", "stage.json"), "w", encoding="utf-8") as f:
            json.dump({"fields": {"main/slow": {"par.@tox": {"value": {"mode": "constant", "value": other}, "pin": False}}}}, f)
        self.fails(1, "an override cannot give main/slow another file", "send")

    def test_a_path_on_the_other_computer_asks_too(self):
        self.source('(let [x (td/baseCOMP :id "x" :externaltox "C:/any.tox")] (outputs :x x))')
        writes = self.writes()
        v = self.fails(3, "load:C:/any.tox#unchecked", "send")
        self.assertEqual((v["approvals_missing"], self.writes()), (["load:C:/any.tox#unchecked"], writes))
        self.assertIn("was not checked", json.dumps(v["notes"]))
        self.ok("send", "--approve", "load:C:/any.tox#unchecked")
        self.settled()
        # A path that is calculated names the parameter, because nobody knows the file.
        self.write_file("path.pyexpr", "'C:/' + 'other.tox'")
        self.source('(let [x (td/baseCOMP :id "x" :externaltox (py-expr Str :source (asset "path.pyexpr") :reads [] :reason "calculated"))] (outputs :x x))')
        v = self.fails(3, "load:main/x.externaltox#unchecked", "send")
        self.assertIn("load:main/x.externaltox#unchecked", v["approvals_missing"])
        # The bridge does not rely on the client.
        self.source('(let [x (td/baseCOMP :id "x" :externaltox "C:/worse.tox")] (outputs :x x))')
        self.plan("--approve", "load:C:/worse.tox#unchecked")
        with open(self.change, encoding="utf-8") as f:
            plan = json.load(f)["plan"]
        from bridge import canon

        def run(n, **more):
            p = dict(plan, **more)
            a = {"protocol": "tdl.host/2", "request_id": n, "plan_hash": canon.digest(p), "plan": p}
            a.update({k: p[k] for k in ("session", "project", "root", "target", "base_revision")})
            return self.runtime.applier.run(a)

        r = run("r1", approvals=[], approvals_required=[])
        self.assertEqual((r["outcome"], r["code"], "load:C:/worse.tox#unchecked" in r["message"]), ("refused", "E731", True))
        # With every approval only the policy can still refuse.
        self.assertIn("load:C:/worse.tox#unchecked", plan["approvals_required"])
        self.assertEqual(run("r2", policy="declared", approvals=plan["approvals_required"])["code"], "E610")
        self.assertEqual(self.op("x").par.externaltox.val, "C:/any.tox")
        for level in ("native", "declared"):
            with open(os.path.join(self.dir, "tdl.toml"), encoding="utf-8") as f:
                text = f.read().split("\n[policy]")[0]
            self.write_file("tdl.toml", text + '\n[policy]\nlevel = "%s"\n' % level)
            self.fails(1, "tdl schema learn", "check")



class Part(Rig):
    """The project that builds the component for the file."""

    example = "tox/part"

    def test_the_component_can_be_saved_and_used_under_another_name(self):
        self.sync()
        o = td.op("/project1/tox_part/pulse")
        self.assertEqual(([c.OPType for c in o.children if c.OPType.startswith(("in", "out"))]), ["inCHOP", "outCHOP"])
        code = [p.expr for c in o.children for p in c.pars("*") if p.mode == type(p.mode).EXPRESSION]
        self.assertEqual((len(code), [x for x in code if "pulse" in x or "parent()" not in x]), (3, []))


if __name__ == "__main__":
    unittest.main()
