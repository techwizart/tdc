"""The mouse on a panel: what `tdl.panel` calculates, frame by frame, in the operators that the production bridge made.

`Play` stands for the part of TouchDesigner that cooks CHOPs. It follows the help of the few classes that are used here and evaluates the expressions
that are really in the parameters. It shows that the arithmetic and the gating are right, not that TouchDesigner behaves as its help says."""
import json
import os
import random
import struct
import types
import unittest

from rig import Rig, td
import test_cli

HOME = "/project1/paint/easel"
CODE = {}
NONE = dict.fromkeys(("lselect", "mselect", "rselect", "u", "v", "insideu", "insidev", "inside", "rollover"), 0)


class Seen:
    """An operator as an expression sees it."""

    def __init__(self, play, o):
        self.play, self.o = play, o
        self.par = Pars(play, o)

    def __getitem__(self, k):
        v = self.play.read(self.o)
        return v[k] if isinstance(k, str) else list(v.values())[k]

    @property
    def width(self):
        return self.play.watch(lambda: self.play.size(self.o)[0])

    @property
    def height(self):
        return self.play.watch(lambda: self.play.size(self.o)[1])


class Pars:
    def __init__(self, play, o):
        self.__dict__.update(play=play, o=o)

    def __getattr__(self, k):
        p = self.o.par[k]
        if p is None:
            raise AttributeError(k)
        if p.isMenu:
            return types.SimpleNamespace(menuIndex=self.play.watch(lambda: list(p.menuNames).index(p.val)))
        return self.play.par(self.o, k)


class Play:
    """Cooks an operator only if something that it read has cooked or changed, as TouchDesigner does. A Null CHOP may cook always."""

    def __init__(self, panels):
        self.panels = panels  # size by name
        self.values = {n: dict(NONE) for n in panels}
        self.queue, self.memo, self.before, self.cooked, self.used, self.stack = {}, {}, {}, {}, {}, []
        self.n = 0

    def watch(self, f):
        """A value that is not a result of an operator. The one that reads it cooks again when it changes."""
        v = f()
        if self.stack:
            self.stack[-1][1].append((f, v))
        return v

    def read(self, o):
        if self.stack:
            self.stack[-1][0].add(o)
        return self.chop(o)

    def par(self, o, k):
        p = o.par[k]
        if p.mode == type(p.mode).EXPRESSION:
            up = lambda n=1: Seen(self, self.above(o, n))  # noqa: E731
            code = CODE.get(p.expr) or CODE.setdefault(p.expr, compile(p.expr, "parameter", "eval"))
            return eval(code, {"__builtins__": {}, "min": min, "max": max, "abs": abs, "op": lambda x: Seen(self, o.parent().op(x)), "parent": up, "me": Seen(self, o)})
        return self.watch(lambda: p.val)

    @staticmethod
    def above(o, n):
        for _ in range(n):
            o = o.parent()
        return o

    def size(self, o):
        if o.name in self.panels:
            return self.panels[o.name]
        return o.par.resolutionw.val, o.par.resolutionh.val

    def frame(self, *events, panel="glass"):
        """One frame. `events` are the changes of panel values since the last one, in order."""
        self.n, self.now, self.before = self.n + 1, set(), dict(self.memo)
        self.events = [dict(self.values[panel])]
        for e in events:
            self.values[panel].update(e)
            self.events.append(dict(self.values[panel]))
        return self

    def look(self, *ops):
        """What is displayed is asked for once a frame."""
        return [dict(self.chop(o)) for o in ops]

    def chop(self, o):
        if o not in self.now:
            self.now.add(o)
            if self.due(o):
                self.stack.append((set(), []))
                v = getattr(self, "_" + o.OPType)(o)
                self.used[o] = self.stack.pop()
                # A Panel CHOP looks at the panel in every frame, but only a change counts for its readers.
                if o.OPType != "panelCHOP" or v != self.memo.get(o):
                    self.memo[o], self.cooked[o] = v, self.n
        return self.memo[o]

    def due(self, o):
        if o not in self.memo or o.OPType == "panelCHOP" or o.OPType == "nullCHOP" and o.par.cooktype.val == "always":
            return True
        ops, seen = self.used[o]
        for x in ops:
            self.chop(x)
        return any(self.cooked[x] == self.n for x in ops) or any(f() != v for f, v in seen)

    def _panelCHOP(self, o):
        names = o.par.select.val.split()
        pick = lambda v: {n: v[n] for n in names}  # noqa: E731
        if not o.par.queue.val:
            return pick(self.events[-1])
        q = self.queue.setdefault(o, [pick(self.events[0])])
        for e in self.events[1:]:
            if pick(e) != q[-1]:
                q.append(pick(e))
        del q[: max(0, len(q) - 1 - o.par.queuesize.val)]
        # The first entry is what stands now. One step per frame.
        if len(q) > 1:
            q.pop(0)
        return q[0]

    def _constantCHOP(self, o):
        out, i = {}, 0
        while o.par["const%dname" % i] is not None and i < o.seq.const.numBlocks:
            # Channels have single precision.
            out[o.par["const%dname" % i].val] = struct.unpack("f", struct.pack("f", float(self.par(o, "const%dvalue" % i))))[0]
            i += 1
        return out

    def source(self, o, i=0):
        return o.inputConnectors[i].connections[0].owner

    def _nullCHOP(self, o):
        return dict(self.read(self.source(o)))

    def _feedbackCHOP(self, o):
        x = self.source(o)
        self.read(x)
        return dict(self.before.get(x) or dict.fromkeys(self.memo[x], 0.0))

    def _holdCHOP(self, o):
        assert o.par.sample.val == "whileon"
        a, on = self.read(self.source(o)), next(iter(self.read(self.source(o, 1)).values())) > 0
        return dict(a) if on else self.memo.get(o) or dict.fromkeys(a, 0.0)


def press(u, v, button="lselect"):
    return {button: 1, "u": u, "v": v, "insideu": u, "insidev": v, "inside": int(0 <= u <= 1 and 0 <= v <= 1), "rollover": int(0 <= u <= 1 and 0 <= v <= 1)}


def move(u, v):
    """The mouse without a button: `u` and `v` stay where they were."""
    on = int(0 <= u <= 1 and 0 <= v <= 1)
    return {"insideu": u, "insidev": v, "inside": on, "rollover": on}


UP = {"lselect": 0, "mselect": 0, "rselect": 0}


class Pointer(Rig):
    """All ways in which a panel shows a picture."""

    example = "paint"

    def test_places_on_the_picture_for_every_fill(self):
        r = random.Random(5)
        fills = ["off", "horizontal", "vertical", "best", "outside", "native"]
        body = " ".join(
            '%s (mouse/pointer (ref glass) (ref size) mode "%s")' % ("p" + f, f) for f in fills)
        gives = " ".join(":%s (get p%s :now)" % (f, f) for f in fills)
        with open(os.path.join(self.dir, "src", "main.tdl"), "w", encoding="utf-8") as f:
            f.write("""(module paint)
(use tdl.panel :as mouse)
(defpatch main []
  (let [glass (td/containerCOMP :id "glass") mode (td/constantCHOP :id "mode" :const0value 1.0)
        size (td/constantTOP :id "size" :outputresolution "custom" :resolutionw 640 :resolutionh 360) %s]
    (outputs %s)))""" % (body, gives))
        self.sync()
        home = td.op("/project1/paint")
        for _ in range(100):
            pw, ph, iw, ih = (r.randint(20, 2000) for _ in range(4))
            home.op("size").par.resolutionw.val, home.op("size").par.resolutionh.val = iw, ih
            u, v = r.random(), r.random()
            for f in fills:
                # An independent calculation: the rectangle of the picture in pixels, in the middle of the panel.
                k = {"off": None, "horizontal": pw / iw, "vertical": ph / ih, "best": min(pw / iw, ph / ih), "outside": max(pw / iw, ph / ih), "native": 1.0}[f]
                w, h = (pw, ph) if k is None else (iw * k, ih * k)
                x, y = (u * pw - (pw - w) / 2) / w, (v * ph - (ph - h) / 2) / h
                now = home.op("p%s_now" % f)
                for event in (move(u, v), press(u, v)):
                    got = Play({"glass": (pw, ph)}).frame(event).look(now)[0]
                    self.assertAlmostEqual(got["x"], x, 5, (f, pw, ph, iw, ih))
                    self.assertAlmostEqual(got["y"], y, 5, (f, pw, ph, iw, ih))
                    if min(abs(x), abs(x - 1), abs(y), abs(y - 1)) > 1e-3:
                        on = 0 < x < 1 and 0 < y < 1
                        self.assertEqual((round(got["over"], 6), round(got["paint"], 6)), (on, on and "lselect" in event), (f, got))


    def test_any_number_above_zero_switches_editing_on(self):
        with open(os.path.join(self.dir, "src", "main.tdl"), "w", encoding="utf-8") as f:
            f.write("""(module paint)
(use tdl.panel :as mouse)
(defpatch main []
  (let [glass (td/containerCOMP :id "glass") mode (td/constantCHOP :id "mode" :const0value 1.0)
        size (td/constantTOP :id "size" :outputresolution "custom" :resolutionw 640 :resolutionh 360) hand (mouse/pointer (ref glass) (ref size) mode "off")]
    (outputs :now (get hand :now) :stroke (get hand :stroke))))""")
        self.sync()
        home = td.op("/project1/paint")
        for value, on in ((0.5, 1), (2.0, 1), (1.0, 1), (0.0, 0), (-1.0, 0)):
            home.op("mode").par.const0value.val = value
            play = Play({"glass": (640, 360)})
            play.frame(press(0.2, 0.2)).look(home.op("hand_stroke"))
            now, s = play.frame(press(0.6, 0.5)).look(home.op("hand_now"), home.op("hand_stroke"))
            self.assertEqual((now["paint"], now["look"], now["over"]), (on, 1 - on, on), value)
            self.assertAlmostEqual(s["x0"], 0.2 if on else 0.6, 5)


class Paint(Rig):
    example = "paint"

    def setUp(self):
        super().setUp()
        self.sync()
        self.home = td.op(HOME)
        self.play = Play({"glass": (1280, 720)})

    def op(self, name=None):
        return self.home.op(name)

    def edit(self, on=True):
        self.home.par.Edit.val = on

    def run_(self, *events):
        return self.play.frame(*events).look(self.op("hand_now"), self.op("hand_stroke"), self.op("hand_drag"))

    def test_the_network_is_complete(self):
        self.settled()
        self.assertEqual([c.owner.name for c in self.op("last").inputConnectors[0].connections], ["blank"])
        self.assertEqual(self.op("surface").par.top.val, "picture")
        # The panel that takes the mouse does not show the picture, so nothing depends on itself.
        self.assertEqual((self.op("glass").par.top.val or "", self.op("hand_place").par.component.val), ("", "glass"))
        self.assertEqual(self.op("switch").par.value0.bindExpr, "parent().par.Edit")

    def test_a_stroke_has_no_gaps_and_starts_and_stops_once(self):
        self.edit()
        r = random.Random(1)
        for _ in range(30):
            self.run_(move(r.random(), r.random()))
            path = [(r.uniform(0.1, 0.9), r.uniform(0.1, 0.9)) for _ in range(r.randint(1, 12))]
            seen = [self.run_(press(*p))[1] for p in path] + [self.run_(UP)[1]]
            self.assertEqual([round(s["on"]) for s in seen], [1] * len(path) + [0])
            self.assertEqual([round(s["start"]) for s in seen], [1] + [0] * len(path))
            self.assertEqual([round(s["stop"]) for s in seen], [0] * len(path) + [1])
            at = None
            for s, (x, y) in zip(seen, path):
                a, b = (s["x0"], s["y0"]), (s["x1"], s["y1"])
                self.assertTrue(all(abs(p - q) < 1e-5 for p, q in zip(b, (x, y))), (b, x, y))
                # The first one is a dot; every other one begins where the last one ended.
                self.assertTrue(all(abs(p - q) < 1e-5 for p, q in zip(a, at or b)), (a, at))
                at = b

    def test_a_mouse_that_rests_changes_nothing(self):
        self.edit()
        self.run_(press(0.2, 0.2))
        self.run_(press(0.6, 0.5))
        for _ in range(5):
            s = self.run_()[1]
            self.assertEqual((round(s["on"]), round(s["start"]), round(s["stop"])), (1, 0, 0))
            self.assertEqual((s["x0"], s["y0"]), (s["x1"], s["y1"]), "the last movement is not drawn again")
        self.assertEqual([round(x[1]["stop"]) for x in (self.run_(UP), self.run_(), self.run_())], [1, 0, 0])

    def test_a_click_within_one_frame_is_a_dot(self):
        self.edit()
        self.run_(move(0.3, 0.4))
        self.assertEqual([round(x[1]["on"]) for x in (self.run_(press(0.3, 0.4), UP), self.run_(), self.run_())], [1, 0, 0])
        # Two clicks within one frame are two dots, one after the other. Only the last place is known.
        seen = [self.run_(*e)[1] for e in ((press(0.3, 0.4), UP, press(0.7, 0.8), UP), (), (), (), ())]
        self.assertEqual([round(s["on"]) for s in seen], [1, 0, 1, 0, 0])
        self.assertEqual([round(s["x1"], 5) for s in seen if s["on"]], [0.7, 0.7])

    def test_leaving_the_panel_ends_the_stroke_and_the_preview(self):
        self.edit()
        self.run_(press(0.5, 0.5))
        for out in ((1.2, 0.5), (0.5, -0.1)):
            now, stroke, _ = self.run_(press(*out))
            self.assertEqual((round(now["over"]), round(stroke["on"])), (0, 0), out)
        # TouchDesigner may also keep the last place on the edge; then `inside` decides.
        now, stroke, _ = self.run_(dict(press(1.0, 0.5), inside=0, rollover=0))
        self.assertEqual((round(now["over"]), round(stroke["on"])), (0, 0))
        # Coming back begins a new stroke. No line leads from where it left.
        s = self.run_(press(0.1, 0.9))[1]
        self.assertEqual((round(s["start"]), round(s["x0"], 5), round(s["y0"], 5)), (1, 0.1, 0.9))
        now = self.run_(UP, move(1.5, 0.5))[0]
        self.assertEqual(round(now["over"]), 0)

    def test_beside_the_picture_nothing_is_drawn(self):
        self.edit()
        self.play.panels["glass"] = (1280, 1440)
        # The picture takes the middle half of the height.
        for v, on in ((0.1, 0), (0.3, 1), (0.7, 1), (0.9, 0)):
            now, stroke, _ = self.run_(press(0.5, v))
            self.assertEqual((round(now["over"]), round(stroke["on"])), (on, on), v)
        self.assertAlmostEqual(self.run_(press(0.5, 0.5))[0]["y"], 0.5)

    def test_edit_mode_separates_drawing_from_looking(self):
        for u, button in ((0.2, "lselect"), (0.3, "mselect"), (0.4, "rselect")):
            now, stroke, drag = self.run_(press(u, 0.6, button))
            self.assertEqual((round(now["look"]), round(now["over"]), round(stroke["on"])), (1, 0, 0), button)
            self.assertAlmostEqual(drag["u"], u)
            # The view stays where it was left.
            self.assertAlmostEqual(self.run_(UP, move(0.9, 0.9))[2]["u"], u)
        self.edit()
        now, stroke, drag = self.run_(press(0.7, 0.7))
        self.assertEqual((round(now["look"]), round(stroke["on"]), round(drag["u"], 5)), (0, 1, 0.4))
        # Only the left button draws, and switching off in the middle of a stroke ends it.
        self.run_(UP)
        self.assertEqual(round(self.run_(press(0.5, 0.5, "rselect"))[1]["on"]), 0)
        self.run_(UP)
        self.assertEqual(round(self.run_(press(0.5, 0.5))[1]["on"]), 1)
        self.edit(False)
        self.assertEqual(round(self.run_(press(0.5, 0.5))[1]["on"]), 0)

    def test_random_mice_keep_the_rules(self):
        for seed in range(25):
            r = random.Random(seed)
            self.play = Play({"glass": (r.randint(100, 2000), r.randint(100, 2000))})
            before = None
            for _ in range(80):
                if r.random() < 0.05:
                    self.edit(r.random() < 0.6)
                p = r.uniform(-0.2, 1.2), r.uniform(-0.2, 1.2)
                k = r.random()
                now, stroke, _ = self.run_(*([press(*p)] if k < 0.5 else [press(*p, "rselect")] if k < 0.6 else [UP, move(*p)] if k < 0.9 else [press(*p), UP]))
                on, edit = stroke["on"], self.home.par.Edit.val
                self.assertIn(round(on, 9), (0, 1))
                self.assertFalse(on and not edit)
                self.assertFalse(now["look"] and edit)
                if on:
                    self.assertTrue(all(-2e-5 <= stroke[c] <= 1 + 2e-5 for c in ("x0", "y0", "x1", "y1")), stroke)
                    joined = before is not None and before["on"]
                    want = (before["x1"], before["y1"]) if joined else (stroke["x1"], stroke["y1"])
                    self.assertTrue(abs(stroke["x0"] - want[0]) < 1e-5 and abs(stroke["y0"] - want[1]) < 1e-5)
                before = stroke

    def test_tools_brush_and_preview_follow_the_controls(self):
        self.edit()
        now, stroke, _ = self.run_(press(0.25, 0.75))
        value = lambda n, k: float(self.play.par(self.op(n), k))  # noqa: E731
        for i, tool in enumerate(("paint", "erase", "soften")):
            self.home.par.Tool.val = tool
            self.assertEqual(value("canvas", "index"), i)
        self.home.par.Radius.val = 0.1
        for n, want in (("mark", (0.25, 0.75, 0.25, 0.75, 0.1, 0.0, 1.0)), ("hint", (0.25, 0.75, 0.25, 0.75, 0.1, 0.004, 1.0))):
            got = [value(n, "vec0value" + c) for c in "xyzw"] + [value(n, "vec1value" + c) for c in "xyz"]
            self.assertTrue(all(abs(a - b) < 1e-5 for a, b in zip(got, want)), (n, got))
        # Three tools and nothing else are on the way back to the feedback.
        self.assertEqual([c.connections[0].owner.name.rpartition("_")[2] for c in self.op("canvas").inputConnectors[:3]], ["painted", "kept", "softened"])

    def test_the_drawing_survives_other_changes(self):
        kept = {n: self.op(n).id for n in ("last", "canvas", "blank", "mark")}
        for old, new in ((":diffr 0.25", ":diffr 0.5"), (":tx 4.0", ":tx 5.0"), ("radius 0.004", "radius 0.006"), (":size 14", ":size 20"), ('"Edit" :button', '"Draw" :button')):
            self.edit_file("src/main.tdl", old, new)
            p = self.plan()
            self.assertFalse([a for a in p["approvals_missing"] if a.endswith(("/last", "/canvas"))], (new, p["approvals_missing"]))
            self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        self.settled()
        self.assertEqual({n: self.op(n).id for n in kept}, kept)

    def test_what_would_clear_the_drawing_asks(self):
        state = "state:main/easel/@/last"
        for old, new in ((":resolutionw 1280 :resolutionh 720 :format", ":resolutionw 1920 :resolutionh 1080 :format"), ('"rgba16float"', '"rgba32float"'), (" :reset clear", " :reset false")):
            self.edit_file("src/main.tdl", old, new)
            n = self.writes()
            self.assertIn(state, self.fails(3, state, "send")["approvals_missing"])
            self.assertEqual(self.writes(), n)
            self.approve(state)
        self.settled()

    def approve(self, *tokens):
        p = self.plan()
        self.assertLessEqual(set(tokens), set(p["approvals_missing"]))
        self.sync(*[x for a in p["approvals_missing"] for x in ("--approve", a)])

    def test_the_active_viewer_belongs_to_the_person(self):
        self.assertTrue(self.home.activeViewer)
        before = self.plan()["base_revision"]
        self.home.activeViewer = False
        p = self.plan()
        self.assertEqual((p["operations"], p["base_revision"]), ([], before))
        self.assertNotIn("activeViewer", json.dumps([p["notes"], self.ok("sync", "pull", "--dry-run")]))
        self.edit_file("src/main.tdl", ":active-viewer true", ":active-viewer false :viewer true")
        self.home.activeViewer = True
        self.assertEqual([o["field"] for o in self.sync()], ["@flag.viewer"])
        self.settled()
        self.assertTrue(self.home.activeViewer)

    def test_a_toggle_before_recovery_is_no_difference(self):
        self.edit_file("src/main.tdl", ':label "Edit"', ':label "Draw"')
        self.edit_file("src/main.tdl", "(td/lightCOMP :id \"lamp\"", "(td/lightCOMP :id \"lamp\" :flags {:active-viewer true}")
        self.edit_file("src/main.tdl", ':id "lamp"', ':id "lamp2"')
        p = self.plan()
        self.plan(*[x for a in p["approvals_missing"] for x in ("--approve", a)])
        _, repair = test_cli.Trouble.lose_reply(self)
        self.fails(5, "E720", *self.apply_args())
        repair()
        self.assertTrue(self.op("lamp2").activeViewer)
        self.op("lamp2").activeViewer = False
        self.assertEqual(self.ok("recover")["requests"][0]["phase"], "confirmed")
        self.settled()

    def test_an_earlier_bridge_is_named_for_the_active_viewer(self):
        calls = self.runtime.listener._server.service.calls
        real = calls["tdl_hello"]

        def earlier(a):
            v = real(a)
            v["capabilities"].pop("personal")
            return v

        calls["tdl_hello"] = earlier
        try:
            self.fails(4, "version 2.11", "plan")
            self.edit_file("src/main.tdl", " :flags {:active-viewer true}", "")
            self.plan()
        finally:
            calls["tdl_hello"] = real


if __name__ == "__main__":
    unittest.main()
