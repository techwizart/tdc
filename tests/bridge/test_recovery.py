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


if __name__ == "__main__":
    unittest.main()
