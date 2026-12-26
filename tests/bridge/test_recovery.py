"""Lost replies, failures, restarts and other clients: nothing is written twice, and nothing is taken for ours that is not."""
import json
import os
import shutil
import threading
import time
import unittest

from rig import Rig, install, quiet, td


class Trouble(Rig):
    def test_lost_reply_is_recovered_without_a_second_write(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        _, repair = self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        n = self.writes()
        self.fails(5, "E720", *self.apply_args())
        repair()
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.assertEqual(self.writes(), n)
        self.settled()

    def test_recovery_rejects_a_replaced_neighbor(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        old = self.op("source1")
        wires, store, tags = self.op("scale1"), dict(old.storage), old.tags
        old.destroy()
        new = self.op().create("constantCHOP", "source1")
        new.par.const0value.val, new.storage, new.tags = 0.25, store, tags
        wires.inputConnectors[0].connect(new.outputConnectors[0])
        self.fails(5, "main/source1", "recover")
        # The copied mark does not make the new object ours.
        path = os.path.join(self.tmp, "live.json")
        self.ok("snapshot", "--out", path)
        with open(path, encoding="utf-8") as f:
            row = next(o for o in json.load(f)["objects"] if o["name"] == "source1")
        self.assertEqual((row["owner"], row["logical_id"], row["opaque"]), (None, None, {"claim": "copied"}))

    def test_recovery_rejects_a_replaced_new_operator(self):
        self.plan()

        def swap():
            old = self.op("result1")
            store, tags, wires = dict(old.storage), old.tags, list(old._wires)
            old.destroy()
            new = self.op().create("nullCHOP", "result1")
            store["tdl_bridge"] = dict(store["tdl_bridge"], op=new.id)
            new.storage, new.tags, new._wires = store, tags, wires

        self.lose_reply(lambda: self.runtime.dispatcher.submit(swap, 5))
        self.fails(5, "E720", *self.apply_args())
        self.fails(5, "main/result1 is not the object that the host created", "recover")
        self.assertFalse(os.path.exists(os.path.join(self.dir, ".tdl/sessions/stage/base.json")))

    def test_a_lost_request_can_never_run_later(self):
        self.plan()
        service = self.runtime.listener._server.service
        real, kept = service.calls["tdl_apply"], []
        service.calls["tdl_apply"] = lambda a: kept.append(a) or (_ for _ in ()).throw(ConnectionError("lost"))
        self.fails(5, "E720", *self.apply_args())
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "not_applied")
        self.assertEqual(self.runtime.applier.run(kept[0])["code"], "E710")
        self.assertEqual(self.inside(), [])
        service.calls["tdl_apply"] = real
        self.sync()

    def test_touchdesigner_that_does_not_answer(self):
        self.plan()
        self.runtime.settings.limits["request_ms"] = 300
        # Not responding at all: nothing is sent, nothing is recorded.
        self.fails(2, "E701", *self.apply_args(), frames=False)
        # Freezing after the checks of the client: the write waits, expires and never runs.
        d, service = self.runtime.dispatcher, self.runtime.listener._server.service
        real = service.calls["tdl_apply"]

        def freeze(a):
            d.pump = lambda *_: 0
            return real(a)

        service.calls["tdl_apply"] = freeze
        self.fails(5, "E720", *self.apply_args())
        service.calls["tdl_apply"] = real
        del d.pump
        for _ in range(20):
            td.frame()
        self.assertEqual(self.inside(), [])
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "not_applied")
        self.assertIn("did not take the request", json.dumps(self.fails(2, "E701", "doctor", frames=False)))

    def test_failure_in_the_middle_is_partial_and_keeps_the_base(self):
        self.sync()
        base = os.path.join(self.dir, ".tdl/sessions/stage/base.json")
        with open(base, encoding="utf-8") as f:
            before = f.read()
        self.edit_file("src/main.tdl", ":const0value 0.25", ":const0value 0.5")
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        td.hooks["normalize"] = lambda p, v: 9.0 if p.name == "gain" else v
        v = self.fails(5, "E721", *self.apply_args())
        self.assertIn("reads back", json.dumps(v))
        td.hooks.clear()
        with open(base, encoding="utf-8") as f:
            self.assertEqual(f.read(), before)
        r = json.loads(self.runtime.journal._db.execute("SELECT receipt FROM requests ORDER BY created DESC").fetchone()[0])
        self.assertEqual([(x["index"], x["ok"]) for x in r["results"]], [(0, False)] if r["results"][0]["ok"] is False else [(0, True), (1, False)])

    def test_a_new_operator_gets_its_code_after_a_stop(self):
        code = "def onStart():\\n    return\\n"
        self.source('(let [e (td/executeDAT :id "e" :active false :content "%s") m (td/constantCHOP :id "m" :const0value 2.0)] (outputs :e e :m m))' % code)
        self.plan()
        td.hooks["normalize"] = lambda p, v: 1 / 0 if p.name == "const0value" else v
        self.fails(5, "E721", *self.apply_args())
        td.hooks.clear()
        # TouchDesigner gave it a text of its own.
        self.assertTrue(self.op("e").text)
        self.assertIn("SetContent", [o["kind"] for o in self.sync()])
        self.assertEqual((self.op("e").text, self.op("m").par.const0value.val), ("def onStart():\n    return\n", 2.0))
        self.settled()

    def test_manual_edit_between_plan_and_apply(self):
        self.sync()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.plan()
        n = self.writes()
        self.op("source1").par.const0value.val = 0.9
        self.fails(3, "E710", *self.apply_args())
        self.assertEqual((self.op("scale1").par.gain.val, self.writes()), (2.0, n))

    def test_a_copy_with_our_marks_is_not_ours(self):
        self.sync()
        copy = td.duplicate(self.op("scale1"), "scale2")
        self.settled()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.sync()
        self.assertEqual((self.op("scale1").par.gain.val, copy.par.gain.val), (3.0, 2.0))

    def test_two_clients_at_once(self):
        self.plan()
        a, b = self.start(*self.apply_args("--request-id", "a")), None
        other = os.path.join(self.tmp, "second")
        shutil.copytree(self.dir, other, ignore=shutil.ignore_patterns(".tdl"))
        first, self.dir = self.dir, other
        b = self.start(*self.apply_args("--request-id", "b"))
        done = {}
        threads = [threading.Thread(target=lambda k=k, p=p: done.__setitem__(k, (p.communicate(), p.returncode))) for k, p in (("a", a), ("b", b))]
        [t.start() for t in threads]
        while any(t.is_alive() for t in threads):
            td.frame()
            time.sleep(0.001)
        self.dir = first
        self.assertEqual(sorted(c for _, c in done.values())[0], 0)
        self.assertNotEqual(sorted(c for _, c in done.values())[1], 0)
        self.assertEqual(len(self.op().children), 3)

    def test_restart_of_the_bridge_keeps_the_session(self):
        self.sync()
        s = self.runtime.host.session
        for _ in range(3):
            quiet(install.restart)
        self.assertEqual(self.runtime.host.session, s)
        self.settled()
        names = [t.name for t in threading.enumerate() if t.name == "tdl-bridge-http"]
        self.assertEqual(len(names), 1)

    def test_reopened_project_needs_an_explicit_rebind(self):
        self.sync()
        old = self.runtime.host.session
        td.reopen()
        new = self.runtime.host.session
        self.assertNotEqual(old, new)
        self.fails(3, "earlier host session", "doctor")
        self.fails(3, "E712", "plan")
        self.fails(3, "E712", "sync", "adopt", "--confirm-session", old)
        self.ok("sync", "adopt", "--confirm-session", new)
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        self.assertEqual(len(self.sync()), 1)
        self.settled()

    def test_a_write_from_an_earlier_session_is_still_known(self):
        self.plan()
        self.lose_reply()
        self.fails(5, "E720", *self.apply_args())
        td.reopen()
        v = self.fails(5, "session", "recover")
        self.assertEqual(v["requests"][0]["status"], "applied")
        self.assertFalse(os.path.exists(os.path.join(self.dir, ".tdl/sessions/stage/base.json")))
        # The way out: the request is closed without a base, then the marked operators are taken over explicitly.
        self.assertEqual(self.ok("recover")["requests"], [])
        self.fails(3, "E731", "plan")
        self.ok("send", "--adopt", "*", *[x for t in self.ok("plan", "--adopt", "*")["approvals_missing"] for x in ("--approve", t)])
        self.settled()


class Stopped(Rig):
    """A request that stops after it made new operators, to which TouchDesigner itself had given values."""

    BODY = """(let [keys (td/tableDAT :id "keys" :content [["pos" "r"] ["0" "1"]])
        ramp (td/rampTOP :id "ramp" :dat (ref keys))
        lamp (td/lightCOMP :id "lamp" :tx 4.0 :tz %s)
        view (td/renderTOP :id "view" :antialias "aa4" :resolutionw %s :resolutionh 1080)]
    (outputs :ramp ramp :view view))"""

    def program(self, tz="3.0", width="1920"):
        self.source(self.BODY % (tz, width))

    def setUp(self):
        super().setUp()
        td.hooks["made"] = self.made
        self.program()

    @staticmethod
    def made(o):
        """What TouchDesigner gives a new operator, which is not what `par.default` says."""
        start = {"renderTOP": {"resolutionw": 1280, "resolutionh": 720}, "lightCOMP": {"tz": 5.0}}.get(o.OPType, {})
        if o.OPType == "rampTOP":
            own = o.parent().create("tableDAT", o.name + "_keys")
            own.dock = o
            o.docked.append(own)
            start = {"dat": own.name}
        for k, v in start.items():
            o._pars[k].__dict__["_val"] = v

    def stop(self, name, param, receipt=lambda r: None):
        """Sends a plan that stops at this parameter. `receipt` changes what the client hears about it."""
        p = self.plan()

        def refuse(par, v):
            if (par.owner.name, par.name) == (name, param):
                raise RuntimeError("not now")
            return v

        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_apply"]

        def answer(a):
            r = json.loads(json.dumps(real(a)))
            receipt(r)
            return r

        td.hooks["normalize"], calls["tdl_apply"] = refuse, answer
        self.fails(5, "E721", *self.apply_args())
        del td.hooks["normalize"]
        calls["tdl_apply"] = real
        return p

    def again(self):
        """Back to a network and a project in which nothing was sent."""
        self.op().destroy()
        shutil.rmtree(os.path.join(self.dir, ".tdl"))

    def overrides(self):
        with open(self.change, encoding="utf-8") as f:
            return {i: sorted(k) for i, k in json.load(f)["overrides"]["fields"].items()}

    def steps(self, p):
        return {(o["id"], o["field"]): o["after"] for o in p["operations"] if o["kind"] == "SetParam"}

    def right(self, width=1920, tz=3.0, tx=4.0):
        """The network is what the program says, nothing counts as made by hand, and nothing is left to send."""
        view, lamp = self.op("view").par, self.op("lamp").par
        self.assertEqual((view.resolutionw.val, view.resolutionh.val, lamp.tx.val, lamp.tz.val, self.op("ramp").par.dat.val), (width, 1080, tx, tz, "keys"))
        self.settled()

    def test_first_values_of_touchdesigner_are_no_edits(self):
        """Wherever the request stops: before the first parameter, between two of one operator, at the last one."""
        for name, param in (("ramp", "dat"), ("lamp", "tx"), ("lamp", "tz"), ("view", "antialias"), ("view", "resolutionh"), ("view", "resolutionw")):
            with self.subTest(at=(name, param)):
                self.stop(name, param)
                made = {o.name: o.id for o in self.inside()}
                p = self.plan()
                self.assertEqual((self.overrides(), [o["kind"] for o in p["operations"] if o["kind"] in ("CreateNode", "DeleteNode")]), ({}, []))
                self.assertEqual(self.steps(p)["main/view", "resolutionw"], 1920)
                # Nothing was sent by itself, and the confirmed base did not move.
                self.assertEqual((self.op("view").par.resolutionw.val, os.path.exists(os.path.join(self.dir, ".tdl/sessions/stage/base.json"))), (1280, False))
                self.approve_all()
                self.right()
                self.assertEqual({o.name: o.id for o in self.inside()}, made)
                self.assertEqual(self.ok("status")["base"]["overrides"], {"fields": {}, "tombstones": []})
            self.again()

    def test_the_program_changes_after_a_stop(self):
        self.stop("view", "resolutionh")
        self.program(tz="7.0", width="2560")
        self.assertEqual(self.steps(self.plan())["main/view", "resolutionw"], 2560)
        self.assertEqual(self.overrides(), {})
        self.approve_all()
        self.right(width=2560, tz=7.0)

    def test_an_operator_that_leaves_the_program_after_a_stop_goes(self):
        self.stop("view", "resolutionh")
        self.source('(let [lamp (td/lightCOMP :id "lamp" :tx 4.0 :tz 3.0)] (outputs :lamp lamp))')
        self.approve_all()
        self.assertEqual([o.name for o in self.inside()], ["lamp"])
        self.settled()

    def test_an_edit_after_a_stop_stays(self):
        self.stop("view", "antialias")
        self.op("lamp").par.tx.val = 9.0
        self.approve_all()
        self.assertEqual((self.op("lamp").par.tx.val, self.op("lamp").par.tz.val), (9.0, 3.0))
        self.assertIn("par.tx", self.overrides()["main/lamp"])
        self.settled()

    def test_without_evidence_a_value_may_be_somebodys(self):
        """No revision, or another one: then a value that is neither at rest nor promised is kept, as an edit is."""
        for change in (lambda r: r.pop("revision"), lambda r: r.update(revision="0" * 64)):
            self.stop("view", "antialias", change)
            self.plan()
            self.assertEqual(self.overrides(), {"main/view": ["par.resolutionh", "par.resolutionw"]})
            self.again()

    def test_a_replaced_operator_is_not_the_one_that_the_request_made(self):
        self.stop("view", "antialias")
        old = self.op("view")
        store, tags = json.loads(json.dumps(old.storage)), set(old.tags)
        old.destroy()
        new = self.op().create("renderTOP", "view")
        store["tdl_bridge"]["op"] = new.id
        new.storage, new.tags = store, tags
        self.fails(3, "E712", "plan")
        # The same if only the receipt names another one, and the revision agrees.
        self.again()
        self.stop("view", "antialias", lambda r: [x.update(handle="other") for x in [*r["results"], *r["created"]] if "handle" in x])
        self.fails(3, "E731", "plan")

    def test_another_session_proves_nothing(self):
        self.stop("view", "antialias")
        td.reopen()
        self.fails(3, "E731", "plan")
        self.assertEqual(self.op("view").par.resolutionw.val, 1280)

    def test_requests_that_stop_one_after_another(self):
        """Each time at another place, once with another program in between. The receipt that fits is the last one, whatever its id."""
        for ids in (("a", "b", "c"), ("f", "e", "d")):
            for i, at in zip(ids, (("lamp", "tz"), ("view", "antialias"), ("view", "resolutionw"))):
                if at[1] == "antialias":
                    self.program(tz="6.0")
                real, self.apply_args = self.apply_args, lambda i=i: Rig.apply_args(self, "--request-id", i)
                p = self.stop(*at)
                self.apply_args = real
                self.assertEqual(self.overrides(), {}, (ids, at, p["operations"]))
            self.approve_all()
            self.right(tz=6.0)
            self.again()
            self.program()

    def test_an_edit_between_two_stops_stays(self):
        self.stop("lamp", "tz")
        self.op("lamp").par.tx.val = 9.0
        self.stop("view", "antialias")
        self.assertIn("par.tx", self.overrides()["main/lamp"])
        # The second receipt fits the network, in which the edit stands already.
        p = self.plan()
        self.assertEqual((self.overrides()["main/lamp"].count("par.tx"), ("main/lamp", "tx") in self.steps(p)), (1, False))
        self.approve_all()
        self.assertEqual(self.op("lamp").par.tx.val, 9.0)
        self.settled()

    def test_an_override_that_was_not_written_yet_is_not_forgotten(self):
        """One from the file in Git, for an operator that the network did not have."""
        os.makedirs(os.path.join(self.dir, "overrides"))
        for pin in (False, True):
            one = {"fields": {"main/view": {"par.resolutionw": {"value": {"mode": "constant", "value": 640}, "pin": pin}}}, "tombstones": []}
            self.write_file("overrides/stage.json", json.dumps(one))
            for _ in range(2):
                self.stop("view", "antialias")
                self.assertEqual(self.overrides(), {"main/view": ["par.resolutionw"]})
            self.approve_all()
            self.right(width=640)
            self.assertEqual(self.ok("status")["base"]["overrides"], one)
            self.again()

    def test_a_value_that_the_host_changed_is_not_accepted(self):
        self.plan()
        td.hooks["normalize"] = lambda p, v: 1000 if (p.owner.name, p.name) == ("view", "resolutionw") else v
        self.fails(5, "reads back", *self.apply_args())
        # The next plan wants the value of the program again, and says so as long as the host does not take it.
        for _ in range(2):
            p = self.plan("--approve", "state:main/view")
            self.assertEqual((self.overrides(), self.steps(p)["main/view", "resolutionw"]), ({}, 1920))
            self.fails(5, "reads back", *self.apply_args())
        del td.hooks["normalize"]
        self.approve_all()
        self.right()


if __name__ == "__main__":
    unittest.main()
