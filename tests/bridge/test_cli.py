"""End to end: the real `tdl` program, the real HTTP listener and dispatcher, a stand-in for the TouchDesigner API."""
import contextlib
import json
import os
import sys
import types
import unittest
import unittest.mock

from rig import Rig, approving, fake_td, install, quiet, td


class Everyday(Rig):
    def test_doctor_create_update_and_empty_replan(self):
        d = self.ok("doctor", env={"TDL_BRIDGE_TOKEN": "unrelated-secret-in-the-environment"})
        self.assertEqual((d["ready_to_write"], d["authentication"], d["live_conformance"]), (True, "none", "modeled"))
        self.assertEqual([o["kind"] for o in self.sync()], ["CreateNode"] * 3)
        self.assertEqual(self.op("result1")._value(), 0.5)
        self.settled()
        before = [self.op(n).id for n in ("source1", "scale1", "result1")]
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        ops = self.sync()
        self.assertEqual([(o["kind"], o["id"], o["field"], o["before"], o["after"]) for o in ops], [("SetParam", "main/scale1", "gain", 2, 3)])
        self.assertEqual(self.op("result1")._value(), 0.75)
        self.assertEqual(before, [self.op(n).id for n in ("source1", "scale1", "result1")])
        self.settled()

    def test_a_value_that_leaves_the_program_goes_back_to_its_default(self):
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 2.0 :postoff (channel src 0) :preoff 1.0")
        self.sync()
        par, before = self.op("scale1").par, self.op("scale1").id
        par.preoff.val = 3.0
        par.align.val = "start"
        self.edit_file("src/main.tdl", " :gain 2.0 :postoff (channel src 0) :preoff 1.0", "")
        sent = self.ok("send", "--dry-run")["notes"]
        p = self.plan()
        self.assertEqual({(o["kind"], o["field"], o["mode"], o["before_mode"]) for o in p["operations"]},
                         {("SetParam", "gain", "default", "constant"), ("SetParam", "postoff", "default", "expression")})
        for note in ("main/scale1.gain goes back to its default, because the program does not set it any more; it was constant 2",
                     "main/scale1.par.preoff is released: the current value stays and may differ from a clean build"):
            self.assertTrue(any(n.startswith(note) for n in p["notes"]) and any(n.startswith(note) for n in sent), p["notes"])
        self.ok(*self.apply_args())
        # What a person set stays, and nothing is left to do.
        self.assertEqual((par.gain.val, par.postoff.val, par.postoff.mode), (1.0, 0.0, fake_td.ParMode.CONSTANT))
        self.assertEqual((par.preoff.val, par.align.val, self.op("scale1").id), (3.0, "start", before))
        self.settled()
        self.assertNotIn("goes back", json.dumps(self.plan()["notes"]))

    def test_the_host_and_the_program_compute_the_same_revision(self):
        self.sync()
        self.op("scale1").par.postoff.val = 1e-7
        self.op("scale1").par.preop.val = "square"
        other = self.op().create("textDAT", "notes")
        other.text = 'Grüße "\\\n\t\x01 \U00010000 '
        odd = self.op().create("tableDAT", "odd")
        odd.rows = lambda val: [["a\tb"]]
        path = os.path.join(self.tmp, "live.json")
        v = self.ok("snapshot", "--out", path)
        host = self.runtime.host
        scope = next(iter(self.runtime.scopes.values()))
        import tdl_bridge_live as live

        self.assertEqual(live.snapshot.build(host, scope, self.runtime.settings.limits).revision, v["revision"])
        with open(path, encoding="utf-8") as f:
            s = json.load(f)
        notes = next(o for o in s["objects"] if o["name"] == "notes")
        self.assertEqual((notes["content"], notes["owner"], notes["logical_id"]), (other.text, None, None))

    def test_a_value_equal_to_the_default_stays_explicit(self):
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 1.0")
        self.sync()
        self.settled()

    def test_single_precision_storage_is_not_a_change(self):
        fake_td.SINGLE.add(("mathCHOP", "gain"))
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 0.035")
        self.sync()
        self.assertNotEqual(self.op("scale1").par.gain.val, 0.035)
        self.settled()
        self.op("scale1").par.gain.val = 0.036
        self.assertEqual(self.plan()["operations"], [])
        self.assertAlmostEqual(self.ok("sync", "pull")["overrides"]["fields"]["main/scale1"]["par.gain"]["value"]["value"], 0.036, 6)

    def test_replay_returns_the_receipt_and_a_reused_id_is_refused(self):
        self.plan()
        args = self.apply_args("--request-id", "one")
        self.ok(*args)
        n = self.writes()
        self.assertTrue(self.ok(*args)["receipt"]["replayed"])
        # A second machine without a local journal reaches the host, which answers from its own.
        call = json.loads(self.runtime.journal._db.execute("SELECT receipt FROM requests").fetchone()[0])
        with open(self.change, encoding="utf-8") as f:
            c = json.load(f)
        a = {k: c["plan"][k] for k in ("session", "project", "root", "target", "base_revision")}
        a.update(protocol="tdl.host/2", request_id="one", plan_hash=c["plan_hash"], plan=c["plan"])
        self.assertEqual(self.runtime.applier.run(a), call)
        a["plan_hash"] = "0" * 64
        self.assertEqual(self.runtime.applier.run(a)["code"], "E711")
        self.assertEqual(self.writes(), n)

    def test_conflict_pull_override_and_write_back(self):
        self.sync()
        self.op("scale1").par.gain.val = 2.5
        self.op("scale1").nodeX = 777
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 3.0")
        n = self.writes()
        self.fails(3, "main/scale1#par.gain", "plan", "--out", self.change)
        self.assertEqual((self.op("scale1").par.gain.val, self.writes()), (2.5, n))
        self.ok("sync", "resolve", "main/scale1#par.gain", "live")
        self.plan()
        self.ok(*self.apply_args())
        self.assertEqual(self.op("scale1").par.gain.val, 2.5)
        self.ok("sync", "release", "main/scale1", "gain")
        self.sync()
        self.assertEqual((self.op("scale1").par.gain.val, self.op("scale1").nodeX), (3.0, 777))
        self.op("scale1").par.gain.val = 4.5
        self.ok("sync", "pull")
        self.settled()
        self.ok("sync", "write-back", "main/scale1", "gain")
        self.assertIn(":gain 4.5", self.read_file("src/main.tdl"))
        self.settled()

    def test_structure_branch_rename_rewire_and_delete(self):
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [a b] :chopop "add") out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out))''')
        self.sync()
        mine = self.op().create("noiseCHOP", "mine")
        self.op("m").nodeX, keep = -50, {n: self.op(n).id for n in ("a", "b", "m", "out", "mine")}
        # A gap in slot 0, a second consumer of `b`, a new branch.
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [(none) b a] :chopop "add") lagged (td/lagCHOP :id "lagged" :inputs [b] :lag1 0.2)
        out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out :w lagged))''')
        kinds = [o["kind"] for o in self.sync()]
        self.assertEqual(sorted(set(kinds)), ["CreateNode", "SetInput"])
        self.assertEqual([None if w is None else w[0].name for w in self.op("m")._wires], [None, "b", "a"])
        self.assertEqual({n: self.op(n).id for n in keep}, keep)
        self.assertEqual((self.op("m").nodeX, mine.valid), (-50, True))
        self.settled()
        # A leaf goes only with an approval.
        self.source('''  (let [a (td/constantCHOP :id "a" :const0value 1.0) b (td/constantCHOP :id "b" :const0value 2.0)
        m (td/mathCHOP :id "m" :inputs [(none) b a] :chopop "add") out (td/nullCHOP :id "out" :inputs [m])] (outputs :v out))''')
        self.assertEqual(self.plan()["approvals_missing"], ["delete:main/lagged"])
        self.fails(3, "delete:main/lagged", *self.apply_args())
        self.sync("--approve", "delete:main/lagged")
        self.assertIsNone(self.op("lagged"))
        self.settled()

    def test_deleting_something_that_others_use_is_refused(self):
        self.sync()
        user = td.op("/project1").create("selectCHOP", "elsewhere")
        user.par.chops.val = "tdl_sandbox/result1"
        self.source('  (let [src (td/constantCHOP :id "source1" :const0value 0.25) scaled (td/mathCHOP :id "scale1" :inputs [src] :gain 2.0)] (outputs :v scaled))')
        self.fails(3, "/project1/elsewhere", "plan", "--approve", "delete:main/result1")
        user.par.chops.val = ""
        user.par.chops.expr = "op('tdl_sandbox').op('x') or parent().op('result1')"
        self.fails(3, "/project1/elsewhere", "plan", "--approve", "delete:main/result1")
        self.assertIsNotNone(self.op("result1"))

    def test_an_instance_source_may_come_from_any_family(self):
        body = '(let [a (td/noiseCHOP :id "a") b (td/tableDAT :id "b") c (td/noiseTOP :id "c") g (td/geometryCOMP :id "g" :instanceop (ref %s) :instancecolorop (ref c))] (outputs :g g))'
        self.source(body % "a")
        self.sync()
        self.settled()
        g = self.op("g")
        self.assertEqual((g.par.instanceop.val, g.par.instancecolorop.val), ("a", "c"))
        self.source(body % "b")
        # An object of a scene keeps nothing, so the change needs no yes.
        self.assertEqual(self.plan()["approvals_missing"], [])
        self.assertEqual([(o["kind"], o.get("field")) for o in self.sync()], [("SetParam", "instanceop")])
        self.settled()
        self.assertEqual((self.op("g") is g, g.par.instanceop.val), (True, "b"))

    def test_references_to_a_renamed_operator_follow(self):
        body = '''  (let [cam (td/cameraCOMP :id "%s" :tz 5.0) r (td/renderTOP :id "r" :camera (ref cam))] (outputs :v r))'''
        for follow in (True, False):
            with self.subTest(touchdesigner_updates_references=follow):
                td.follow_renames = follow
                self.source(body % "cam")
                if follow:
                    self.sync()
                cam = self.op("cam").id
                self.op("cam").name = "eye"
                if not follow:
                    self.op("r").par.camera.val = "eye"
                self.assertEqual([x["field"] for x in self.plan()["operations"] if x["kind"] == "SetParam"], [])
                self.ok("sync", "pull")
                self.ok("sync", "release", "main/cam", "name")
                self.assertEqual([x["kind"] for x in self.sync()], ["RenameNode"])
                self.assertEqual((self.op("cam").id, self.op("r").par.camera.val), (cam, "cam"))
                self.settled()

    def test_a_project_may_approve_removals_in_advance(self):
        two = '(let [a (td/constantCHOP :id "a") b (td/nullCHOP :id "b" :inputs [a])] (outputs :a a%s))'
        self.source(two % " :b b")
        self.sync()
        self.source('(outputs :a (td/constantCHOP :id "a"))')
        v = self.fails(3, "delete:main/b", "send")
        self.assertEqual((v["approvals_missing"], v["approved_by_project"]), (["delete:main/b"], []))
        # The other kind is no yes to this one.
        self.approve_in_advance("state")
        self.assertEqual(self.fails(3, "delete:main/b", "send")["approved_by_project"], [])
        self.edit_file("tdl.toml", '["state"]', '["state", "delete"]')
        for command in (("plan",), ("send", "--dry-run")):
            v = self.ok(*command)
            self.assertEqual((v["approved_by_project"], v.get("approvals_missing", [])), (["delete:main/b"], []), command)
        self.assertIsNotNone(self.op("b"))
        # What somebody approved by hand is not said to come from the project.
        self.assertEqual(self.ok("send", "--dry-run", "--approve", "delete:main/b")["approved_by_project"], [])
        v = self.ok("send")
        self.assertEqual((v["approved_by_project"], v["sent"], self.op("b")), (["delete:main/b"], True, None))
        # Ownership is another question: nothing of a person goes, whatever is approved.
        self.source(two % " :b b")
        self.ok("send")
        self.op().create("nullCHOP", "mine").inputConnectors[0].connect(self.op("b").outputConnectors[0])
        self.source('(outputs :a (td/constantCHOP :id "a"))')
        writes = self.writes()
        self.fails(3, "E731", "send")
        self.assertEqual((self.writes(), self.op("b") is not None), (writes, True))

    def test_observation_is_bounded(self):
        self.sync()
        v = self.ok("observe", "main/result1", "--samples", "4")["operators"][0]
        self.assertEqual((v["name"], v["channels"][0]["values"], v["cook"]["forced"]), ("result1", [0.5], False))
        self.assertEqual(self.op("result1").totalCooks, 0)
        self.assertTrue(self.ok("observe", "result1", "--cook")["operators"][0]["cook"]["forced"])
        self.fails(2, "no operator", "observe", "elsewhere")
        image = self.op().create("constantTOP", "picture")
        jpg = os.path.join(self.tmp, "p.jpg")
        self.ok("observe", "picture", "--preview", jpg)
        self.assertEqual(os.path.getsize(jpg), 8)

    def pictured(self, w, h):
        """An image operator beside the program, and the path for a picture where an older one lies."""
        self.sync()
        image = self.op().create("constantTOP", "picture")
        image.__dict__.update(width=w, height=h)
        jpg = os.path.join(self.tmp, "p.jpg")
        with open(jpg, "w") as f:
            f.write("an older picture")
        return image, jpg

    def test_no_picture_is_an_error_and_leaves_no_older_one(self):
        _, jpg = self.pictured(40000, 64)
        v = self.fails(2, "larger than 1280x720", "observe", "picture", "--preview", jpg)
        self.assertEqual((v["ok"], v["operators"][0]["size"], os.path.exists(jpg)), (False, [40000, 64], False))
        for name in ("result1", "elsewhere"):
            with open(jpg, "w") as f:
                f.write("an older picture")
            self.fails(2, "only image operators" if name == "result1" else "no operator", "observe", name, "--preview", jpg)
            self.assertFalse(os.path.exists(jpg), name)
        # A mistake in the command itself touches nothing.
        with open(jpg, "w") as f:
            f.write("an older picture")
        self.fails(2, "exactly one", "observe", "picture", "result1", "--preview", jpg)
        self.assertTrue(os.path.exists(jpg))

    def test_a_larger_image_is_scaled_down(self):
        image, jpg = self.pictured(2560, 720)
        # The pixels as TouchDesigner gives them: the lowest row first; red, green, blue, alpha; values beyond 0 and 1.
        low, high = [1.0, 0.0, 0.0, 0.5], [0.0, -1.0, 3.0, 1.0]
        for channels, want in ((4, [[[255, 0, 0]], [[0, 0, 255]]]), (1, [[0], [255]])):
            pixels = Pixels([[low[:channels]], [high[:channels]]])
            image.numpyArray = lambda delayed=False, writable=False, neverNone=False, p=pixels: p
            with libraries() as asked:
                v = self.ok("observe", "picture", "--preview", jpg)["operators"][0]
            self.assertEqual((v["size"], v["preview"]["size"], asked["size"]), ([2560, 720], [1280, 360], (1280, 360)))
            self.assertNotIn("preview_size", v)
            with open(jpg, encoding="utf-8") as f:
                self.assertEqual(json.load(f), want)
        self.assertEqual(sorted(o.name for o in self.inside()), ["picture", "result1", "scale1", "source1"], "nothing was made for it")
        # One that fits goes as TouchDesigner writes it, and one that is only too wide too, if the library is not there.
        image.__dict__.update(width=1600, height=200)
        self.assertEqual(self.ok("observe", "picture", "--preview", jpg)["operators"][0]["preview"]["size"], [1600, 200])

    def test_an_older_bridge_is_told_apart(self):
        _, jpg = self.pictured(4000, 3000)
        old = self.runtime.host.look
        self.runtime.host.look = lambda *a: {k: v for k, v in old(*a).items() if k not in ("script_errors", "preview_size")}
        self.fails(2, "3.2.0 or newer", "observe", "picture", "--preview", jpg)


class Pixels(list):
    """What the bridge asks of an array, on nested lists."""

    @property
    def shape(self):
        return (len(self), len(self[0]), *([len(self[0][0])] if isinstance(self[0][0], list) else []))

    def __getitem__(self, i):
        if not isinstance(i, tuple):
            return Pixels(list.__getitem__(self, i)) if isinstance(i, slice) else list.__getitem__(self, i)
        rows, columns, order = i
        pick = lambda p: p[order] if isinstance(order, int) else [p[k] for k in order]
        return Pixels([[pick(p) for p in list.__getitem__(r, columns)] for r in list.__getitem__(self, rows)])

    def each(self, f):
        deep = lambda x: [deep(y) for y in x] if isinstance(x, list) else f(x)
        return Pixels(deep(list(self)))

    def __mul__(self, k):
        return self.each(lambda x: x * k)

    def astype(self, kind):
        return self.each(int)


@contextlib.contextmanager
def libraries():
    """OpenCV and NumPy as far as the bridge uses them. The JPEG is the list of the pixels."""
    asked = {}

    class Data(bytes):
        def tobytes(self):
            return bytes(self)

    cv2, numpy = types.ModuleType("cv2"), types.ModuleType("numpy")
    cv2.INTER_AREA, cv2.IMWRITE_JPEG_QUALITY = 3, 1
    cv2.resize = lambda p, size, interpolation: asked.update(size=size) or p
    cv2.imencode = lambda kind, p, options: (True, Data(json.dumps(p).encode()))
    numpy.nan_to_num = lambda p: p
    numpy.clip = lambda p, a, b: p.each(lambda x: min(max(x, a), b))
    with unittest.mock.patch.dict(sys.modules, cv2=cv2, numpy=numpy):
        yield asked


class Visual(Rig):
    example = "audio-visual"
    # One everyday test with the catalog as it is.
    full_catalog = True

    def test_a_channel_drives_an_image(self):
        self.sync()
        glow = td.op("/project1/tdl_visual/glow")
        self.assertEqual((glow.par.brightness1.expr, glow.par.brightness1.mode.name), ("op('smooth')[0]", "EXPRESSION"))
        self.assertEqual(self.plan()["operations"], [])
        # Expressions that a person writes are read and kept as text.
        glow.par.brightness1.expr = "__import__('os').system('x')"
        v = self.ok("sync", "pull", "--dry-run")
        self.assertIn("__import__", json.dumps(v))


class Open(Rig):
    """No list of permitted operators, no policy, no prepared component."""

    def test_the_component_is_created_with_everything_above_it(self):
        self.edit_file("tdl.toml", 'root = "/project1/tdl_sandbox"', 'root = "/show/scenes/main"')
        d = self.ok("doctor")
        self.assertIn("will be created", json.dumps(d))
        self.assertIsNone(td.op("/show"))
        self.sync()
        self.assertEqual(sorted(o.name for o in td.op("/show/scenes/main").children), ["result1", "scale1", "source1"])
        self.settled()
        self.ok("doctor")

    def test_any_operator_and_expression_is_accepted(self):
        self.source('''  (let [mic (td/audiodeviceinCHOP :id "mic") net (td/oscinCHOP :id "net" :port 7000)
        movie (td/moviefileinTOP :id "movie" :file "C:/clips/a.mov")
        level (td/levelTOP :id "level" :inputs [movie] :brightness1 (py-expr F32 :source (asset "bright.pyexpr") :reason "free form"))]
    (outputs :a mic :b net :c level))''')
        self.write_file("bright.pyexpr", "absTime.seconds % 1")
        self.sync()
        self.assertEqual(self.op("movie").par.file.val, "C:/clips/a.mov")
        self.assertEqual(self.op("level").par.brightness1.expr, "absTime.seconds % 1")
        self.settled()

    def test_everything_deleted_by_hand_is_sent_again(self):
        self.sync()
        for o in self.inside():
            o.destroy()
        self.assertIn("nothing of the earlier network is left", json.dumps(self.plan()["notes"]))
        self.assertEqual([o["kind"] for o in self.sync()], ["CreateNode"] * 3)
        self.settled()
        # Also with the component itself, and after the project was opened again without saving.
        self.op().destroy()
        self.sync()
        td.reopen()
        self.op().destroy()
        self.ok("doctor")
        self.sync()
        self.settled()
        # One missing operator is a decision, not an accident.
        self.op("result1").destroy()
        self.assertIn("main/result1 was deleted by hand", json.dumps(self.ok("sync", "pull")["notes"]))
        for _ in range(2):
            self.settled()
            self.assertIsNone(self.op("result1"))
        # It comes back when somebody says so.
        self.ok("sync", "resolve", "main/result1", "source")
        self.assertEqual([(o["kind"], o["id"]) for o in self.sync()], [("CreateNode", "main/result1")])
        self.settled()

    def test_joints_and_merges_can_be_taken_apart(self):
        full = '''  (let [%s all (td/mergeCHOP :id "all" :inputs [%s]) base (td/nullCOMP :id "base") arm (td/nullCOMP :id "arm" :parentobject (ref base))]
    (outputs :v all :w arm))'''
        n = lambda k: (" ".join('c%d (td/constantCHOP :id "c%d")' % (i, i) for i in k), " ".join("c%d" % i for i in k))  # noqa: E731
        self.source(full % n(range(14)))
        self.sync()
        self.settled()
        self.source('  (let [%s all (td/mergeCHOP :id "all" :inputs [%s])] (outputs :v all))' % n((9, 3)))
        need = self.plan()["approvals_missing"]
        self.assertIn("delete:main/arm", need)
        self.sync(*approving(need))
        self.assertEqual([w[0].name for w in self.op("all")._wires], ["c9", "c3"])
        self.assertEqual(sorted(o.name for o in self.inside()), ["all", "c3", "c9"])
        self.settled()

    def test_sorting_and_notes(self):
        self.write_file("src/main.tdl", '''(module stage)
; A chain. Each instance is alike.
(define-syntax chain
  (syntax-rules ()
    ((_ v) (let [%s] n7))))
(defpatch main []
  (let [; Sources. Two of them.
        a (td/constantCHOP :id "a") b (td/constantCHOP :id "b")

        ; Work.
        x (chain a)
        y (chain b)
        all (td/mergeCHOP :id "all" :inputs [x y])]
    (outputs :v all)))''' % " ".join('n%d (td/nullCHOP :id "n%d" :inputs [%s])' % (i, i, "n%d" % (i - 1) if i else "v") for i in range(8)))
        self.sync()
        mine = self.op().create("noiseCHOP", "mine")
        self.op("a").nodeX, mine.nodeX = 5000, 77
        v = self.ok("layout")
        self.assertEqual((v["moved"], v["notes"]), (1, 4))
        notes = {o.par.Titletext.val: o for o in self.op()._kids if o.utility}
        self.assertEqual(sorted(notes), ["Sources", "Work", "x: A chain", "y: A chain"])
        self.assertEqual(notes["x: A chain"].par.Bodytext.val, "Each instance is alike.")
        # Every operator lies in exactly one box, boxes do not touch, and signals run to the right.
        box = {t: (o.nodeX, o.nodeY, o.nodeX + o.nodeWidth, o.nodeY + o.nodeHeight) for t, o in notes.items()}
        for o in self.inside():
            home = [t for t, (l, b, r, u) in box.items() if l <= o.nodeX and o.nodeX + 130 <= r and b <= o.nodeY and o.nodeY + 90 <= u]
            self.assertEqual(len(home), 0 if o is mine else 1, (o.name, home))
        rows = list(box.values())
        for i, p in enumerate(rows):
            for q in rows[:i]:
                self.assertTrue(p[2] <= q[0] or q[2] <= p[0] or p[3] <= q[1] or q[3] <= p[1])
        self.assertLess(self.op("a").nodeX, self.op("x_n0").nodeX)
        self.assertLess(self.op("x_n0").nodeX, self.op("x_n7").nodeX)
        self.assertEqual(mine.nodeX, 77)
        # Notes are no part of the graph, stay single, and go with their paragraph.
        self.settled()
        ids = {o.id for o in notes.values()}
        self.assertEqual(self.ok("layout")["moved"], 0)
        self.assertEqual({o.id for o in self.op()._kids if o.utility}, ids)
        self.edit_file("src/main.tdl", "        ; Work.\n", "")
        self.edit_file("src/main.tdl", '(td/constantCHOP :id "b")\n\n', '(td/constantCHOP :id "b")\n')
        # Now one comment is about the start and the end. The end stands in a note of its own, behind what feeds it.
        v = self.ok("layout")
        self.assertLess(max(self.op(n).nodeX for n in ("a", "x_n7", "y_n7")), self.op("all").nodeX)
        self.assertEqual(v["notes"], 4)

    def test_work_inside_a_component_is_still_protected(self):
        self.source('  (let [b (td/nullCOMP :id "b") k (td/constantCHOP :id "k")] (outputs :v b :w k))')
        self.sync()
        self.op("b").create("noiseCHOP", "mine")
        self.source('  (let [k (td/constantCHOP :id "k")] (outputs :w k))')
        self.fails(3, "E731", "plan", "--approve", "delete:main/b")
        self.assertIsNotNone(self.op("b"))

    def test_another_build_or_catalog_is_still_reported(self):
        self.fails(4, "E401", "--catalog", "2025.33550-macos-arm64", "plan")
        td.app.build = "2025.99999"
        self.addCleanup(setattr, td.app, "build", "2025.33550")
        self.fails(4, "E401", "doctor")

    def test_writes_can_be_switched_off_in_the_project(self):
        self.edit_file("tdl.toml", "mutations = true", "mutations = false")
        self.plan()
        self.fails(2, "E703", *self.apply_args())
        self.assertEqual((self.op(), self.writes()), (None, 0))


class Versions(Rig):
    def test_a_bridge_of_another_protocol_is_refused_with_the_way_out(self):
        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_hello"]
        self.addCleanup(calls.__setitem__, "tdl_hello", real)
        calls["tdl_hello"] = lambda a: real(dict(a, protocol="tdl.host/1"))
        self.fails(4, "install.install()", "plan")
        calls["tdl_hello"] = lambda a: dict(real(a), protocol="tdl.host/1")
        self.fails(4, "install.install()", "plan")
        self.assertIsNone(self.op())


class Adoption(Rig):
    def test_existing_operators_are_taken_over_explicitly(self):
        a, b = self.sandbox().create("constantCHOP", "source1"), self.op().create("mathCHOP", "scale1")
        self.op().create("noiseCHOP", "mine")
        a.par.const0value.val, b.par.gain.val = 0.25, 2.0
        b.inputConnectors[0].connect(a.outputConnectors[0])
        self.fails(3, "E731", "plan")
        self.source('  (let [src (td/constantCHOP :id "source1" :const0value 0.25) scaled (td/mathCHOP :id "scale1" :inputs [src] :gain 9.0)] (outputs :v scaled))')
        self.edit_file("src/main.tdl", ":gain 9.0", ":gain 2.0")
        self.assertEqual(a.storage, {})
        self.ok("send", "--adopt", "source1", "--adopt", "scale1", "--approve", "adopt:main/source1", "--approve", "adopt:main/scale1")
        self.settled()
        self.edit_file("src/main.tdl", ":gain 2.0", ":gain 5.0")
        self.sync()
        self.assertEqual(b.par.gain.val, 5.0)
        # State that another version confirmed is refused, and the network taken over again as it stands.
        path = os.path.join(self.dir, ".tdl/sessions/stage/base.json")
        with open(path, encoding="utf-8") as f:
            old = f.read()
        self.assertIn('"tdl.base/2"', old)
        self.write_file(".tdl/sessions/stage/base.json", old.replace("tdl.base/2", "tdl.base/1"))
        self.fails(2, "tdl send --adopt '*'", "plan")
        os.remove(path)
        b.par.gain.val = 6.0
        self.edit_file("src/main.tdl", ":gain 5.0", ":gain 6.0")
        self.ok("send", "--adopt", "*", *[x for t in self.ok("plan", "--adopt", "*")["approvals_missing"] for x in ("--approve", t)])
        self.settled()
        quiet(install.unadopt, ["source1", "scale1"])
        self.assertEqual((a.storage, a.tags, a.valid), ({}, set(), True))


class Plugins(Rig):
    # What the bridge has and the catalog lacks is a plugin.
    full_catalog = True
    PROGRAM = """  (let [clock (td/constantCHOP :id "clock" :const0value 0.5)
        beat (td/beatfinderCHOP :id "beat" :inputs [clock] :Method "flux" :Threshold 0.25 :Hold true)
        out (td/nullCHOP :id "out" :inputs [beat])]
    (outputs :v out))"""

    def test_a_plugin_is_learned_and_used_like_any_other_operator(self):
        self.source(self.PROGRAM)
        self.fails(1, "E301", "check")
        v = self.ok("schema", "learn", "--list")
        self.assertEqual([c["class"] for c in v["custom"]], ["beatfinderCHOP"])
        self.assertFalse(os.path.exists(os.path.join(self.dir, "custom-operators.json")))
        # The TouchDesigner project does not use it yet, so somebody has to name it before one is made.
        v = self.ok("schema", "learn")
        self.assertEqual((v["learned"], v["by_name"]), ([], ["beatfinderCHOP"]))
        v = self.ok("schema", "learn", "beatfinderCHOP")
        self.assertEqual([c["class"] for c in v["learned"]], ["beatfinderCHOP"])
        self.assertEqual(self.ok("schema", "inspect", "beatfinderCHOP", "Method")["declared"]["menu"]["values"], ["energy", "flux"])
        self.sync()
        self.assertEqual((self.op("beat").par.Method.val, self.op("beat").par.Threshold.val, self.op("beat").par.Hold.val), ("flux", 0.25, True))
        self.settled()
        self.assertEqual(self.op().parent().op("probe"), None)
        self.assertEqual([o.OPType for o in td.op("/tdl_bridge/probe").children], [])

    def test_mistakes_with_a_plugin_are_found_before_sending(self):
        self.source(self.PROGRAM)
        self.ok("schema", "learn", "beatfinderCHOP")
        self.edit_file("src/main.tdl", ":Threshold", ":Treshold")
        self.fails(1, "E302", "check")
        self.edit_file("src/main.tdl", ":Treshold 0.25", ':Threshold "high"')
        self.fails(1, "E210", "check")
        self.fails(1, "cannot create a wrongCHOP", "schema", "learn", "wrongCHOP")


if __name__ == "__main__":
    unittest.main()
