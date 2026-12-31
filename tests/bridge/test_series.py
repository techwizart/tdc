"""Several looks with time in between: `tdl observe --frames` and `--rate`, also while controls hold other values."""
import os
import time
import unittest

from rig import Rig, td

PROGRAM = """  (let [stage (component [shot (choice "wide" ["wide" "face"])] (td/constantCHOP :id "a"))
        out (td/constantTOP :id "out")]
    (outputs :s stage :o out))"""


class Series(Rig):
    def setUp(self):
        super().setUp()
        self.source(PROGRAM)
        self.approve_all()
        self.jpg = os.path.join(self.tmp, "look.jpg")
        self.out, self.taken = self.op("out"), []
        self.out.saveByteArray = self.picture

    def picture(self, kind, quality=1.0):
        self.taken.append((td.absTime.frame, self.op("stage").par.Shot.val))
        return bytearray(b"picture %d" % len(self.taken))

    def look(self, *more, at="out"):
        return ["observe", at, *more]

    def series(self, n, *more, every="0.05"):
        return self.look("--preview", self.jpg, "--frames", str(n), "--every", every, *more)

    def file(self, i):
        return os.path.join(self.tmp, "look-%03d.jpg" % i)

    def older(self, *files):
        for f in files:
            with open(f, "w") as o:
                o.write("older")

    def read(self, f):
        with open(f, "rb") as o:
            return o.read()

    def every_frame(self, act):
        """Does something in each frame, as TouchDesigner cooks what somebody looks at."""
        frame = td.frame

        def more():
            act()
            frame()

        td.frame = more
        self.addCleanup(td.__dict__.pop, "frame", None)

    # ---- pictures

    def test_each_picture_has_its_file_and_its_frame(self):
        self.older(self.jpg)
        v = self.ok(*self.series(3))
        p = v["pictures"]
        self.assertEqual([x["written"] for x in p], [self.file(i) for i in (1, 2, 3)])
        self.assertEqual([self.read(x["written"]) for x in p], [b"picture 1", b"picture 2", b"picture 3"])
        self.assertEqual([x["frame"] for x in p], [f for f, _ in self.taken])
        self.assertEqual(p[0]["seconds"], 0)
        self.assertTrue(p[1]["seconds"] >= 0.04 and p[2]["seconds"] >= p[1]["seconds"] + 0.04, p)
        self.assertEqual((self.read(self.jpg), v["operators"][0]["name"]), (b"older", "out"), "the name without a number belongs to somebody else")
        self.assertNotIn("clock", v["operators"][0])

    def test_an_error_in_the_middle_keeps_what_is_finished(self):
        self.older(*map(self.file, (1, 2, 3, 4)))
        take = self.out.saveByteArray
        self.out.saveByteArray = lambda *a, **k: take(*a, **k) if len(self.taken) < 2 else (_ for _ in ()).throw(RuntimeError("no more"))
        v = self.fails(2, "2 of 4 pictures are finished", *self.series(4))
        self.assertEqual([x["written"] for x in v["pictures"]], [self.file(1), self.file(2)])
        self.assertEqual([os.path.exists(self.file(i)) for i in (1, 2, 3, 4)], [True, True, False, False])
        self.assertEqual(self.read(self.file(2)), b"picture 2")

    def test_the_bridge_goes_on_between_two_pictures(self):
        self.ok(*self.series(2, every="0.3"))
        self.assertGreater(self.taken[1][0] - self.taken[0][0], 20)

    # ---- the rate

    def test_the_rate_is_what_the_operator_did_by_itself(self):
        def cooks():
            self.out.totalCooks += td.absTime.frame % 2

        self.every_frame(cooks)
        self.out.cook = lambda force=False: self.fail("cooked by force")
        # The bridge's own work is not counted, however long it takes.
        real = self.runtime.host.look

        def slow(*a):
            self.out.totalCooks += 1000
            time.sleep(0.2)
            return real(*a)

        self.runtime.host.look = slow
        u = self.ok(*self.look("--rate", "1"))["operators"][0]["updates"]
        self.assertAlmostEqual(u["cooks"] / u["frames"], 0.5, 1)
        self.assertTrue(0.95 <= u["seconds"] < 1.15, u)
        self.assertAlmostEqual(u["per_second"], u["cooks"] / u["seconds"], delta=1)
        self.assertAlmostEqual(u["frames_per_second"], u["frames"] / u["seconds"], delta=1)
        self.assertNotIn("note", u)
        self.assertEqual(self.taken, [])

    def test_what_nobody_asks_for_is_no_performance_problem(self):
        v = self.ok("observe", "out", "stage", "--rate", "1")
        for o in v["operators"]:
            u = o["updates"]
            self.assertEqual((u["cooks"], u["per_second"], u["frames"] > 0), (0, 0, True))
            self.assertIn("nothing asks for it", u["note"])
        self.assertEqual((v["ok"], v.get("diagnostics")), (True, None))

    def test_a_host_that_stands_still_says_nothing_about_the_operator(self):
        self.every_frame(lambda: setattr(td.absTime, "frame", 499))
        u = self.ok(*self.look("--rate", "1"))["operators"][0]["updates"]
        self.assertEqual(u["frames"], 0)
        self.assertIn("did not go on", u["note"])

    def test_an_operator_that_is_replaced_meanwhile_has_no_rate(self):
        n = []

        def swap():
            n.append(1)
            if len(n) == 400:
                self.out.destroy()
                self.op().create("constantTOP", "out")

        self.every_frame(swap)
        self.fails(2, "was replaced", *self.look("--rate", "2"))

    # ---- what does not go together

    def test_what_would_falsify_or_never_fit_is_refused_before_anything_happens(self):
        self.older(self.jpg, self.file(1))
        mistakes = [
            (self.look("--rate", "1", "--cook"), "cannot be used with"), (self.look("--rate", "1", "--preview", self.jpg), "cannot be used with"),
            (self.series(2, "--rate", "1"), "cannot be used with"), (self.look("--frames", "2"), "--preview"), (self.look("--preview", self.jpg, "--every", "1"), "--frames"),
            (self.series(0), "1 to 32"), (self.series(33), "1 to 32"), (self.series(2, every="61"), "0 to 60"), (self.series(2, every="nan"), "0 to 60"),
            (self.look("--rate", "0.5"), "1 to 60"), (self.look("--rate", "61"), "1 to 60"),
            (self.look("--rate", "60", "--with", "stage#Shot=face"), "at most 60 seconds"), (self.series(32, "--with", "stage#Shot=face", every="2"), "at most 60 seconds"),
        ]
        for args, why in mistakes:
            with self.subTest(args=args):
                p = self.start(*args)
                out, e = p.communicate()
                self.assertEqual(p.returncode, 2)
                self.assertIn(why, out + e)
        self.assertEqual((self.read(self.jpg), self.read(self.file(1)), self.runtime.trials.ended, self.taken), (b"older", b"older", {}, []))

    def test_an_older_bridge_is_named(self):
        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_observe"]
        self.addCleanup(calls.update, tdl_observe=real)

        def older(a):
            v = real(a)
            [o.pop("clock") for o in v["operators"]]
            return v

        calls["tdl_observe"] = older
        self.fails(4, "need version 3.4.0", *self.look("--rate", "1"))
        v = self.fails(4, "need version 3.4.0", *self.series(2))
        self.assertEqual((v["pictures"], "operators" in v), ([], False))
        self.assertFalse(os.path.exists(self.file(1)))
        self.ok(*self.look("--preview", self.jpg))

    # ---- while controls hold other values

    def test_every_picture_shows_the_values_and_they_come_back(self):
        v = self.ok(*self.series(3, "--with", "stage#Shot=face", "--settle", "0.1"))
        self.assertEqual(([s for _, s in self.taken], self.op("stage").par.Shot.val), (["face"] * 3, "wide"))
        self.assertEqual((len(v["pictures"]), v["trial"]["ended_by"]), (3, "client"))
        self.assertNotIn("trial_id", self.ok(*self.look()))

    def test_the_deadline_covers_the_whole_series(self):
        for more, lasts in ((self.series(3, every="20"), 40), (self.look("--rate", "50"), 50)):
            with self.subTest(lasts=lasts):
                p = self.start(*more, "--with", "stage#Shot=face", "--settle", "5")
                while not self.runtime.trials.active:
                    td.frame()
                    time.sleep(0.001)
                p.kill()
                p.communicate()
                left = next(iter(self.runtime.trials.active.values())).end - time.monotonic()
                self.runtime.trials.end_all("client")
                self.assertTrue(lasts + 5 + 55 < left <= 120, left)

    def test_a_series_that_is_interrupted_keeps_only_pictures_with_the_values(self):
        def other():
            if len(self.taken) == 2 and self.runtime.trials.active:
                self.runtime.trials.end_all("request")

        self.every_frame(other)
        v = self.fails(2, "2 of 4 pictures are finished", *self.series(4, "--with", "stage#Shot=face", "--settle", "0"))
        self.assertEqual((len(v["pictures"]), v["trial"]["ended_by"]), (2, "request"))
        self.assertEqual([os.path.exists(self.file(i)) for i in (1, 2, 3, 4)], [True, True, False, False])
        self.assertEqual([s for _, s in self.taken[:2]], ["face", "face"])

    def test_a_rate_with_values_that_were_gone_is_no_result(self):
        began = []

        def other():
            if self.runtime.trials.active and began.append(1) is None and len(began) == 300:
                self.runtime.trials.end_all("save")

        self.every_frame(other)
        v = self.fails(2, "the project was saved", *self.look("--rate", "2", "--with", "stage#Shot=face", "--settle", "0"))
        self.assertNotIn("updates", str(v))


if __name__ == "__main__":
    unittest.main()
