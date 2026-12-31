"""Networks that nobody wrote in TDL are put in order through the bridge, and nothing but places changes."""
import os
import sys
import unittest

from rig import Rig, td


def places(home):
    return {o.path: [o.nodeX, o.nodeY, o.nodeWidth, o.nodeHeight] for x in [home, *(c for c in home._kids if c.isCOMP)] for o in x._kids}


class Arrange(Rig):
    def made(self):
        """A network as people leave it: everything on a heap, one wire backwards, a shader with docked code, and a component with contents."""
        home = td.op("/project1").create("baseCOMP", "byhand")
        make = lambda kind, name, x=0, y=0, where=home: self.at(where.create(kind, name), x, y)  # noqa: E731
        a, b, c = make("constantCHOP", "a", 900), make("mathCHOP", "b", 450, 20), make("nullCHOP", "c")
        b.inputConnectors[0].connect(a.outputConnectors[0])
        c.inputConnectors[0].connect(b.outputConnectors[0])
        code = make("textDAT", "code", 40, 10)
        shade = make("nullTOP", "shade", 30, 5)
        code.dock = shade
        shade.docked.append(code)
        box = make("baseCOMP", "box", 10, 10)
        for i in range(12):
            make("constantCHOP", "k%d" % i, 0, -100 * i, box)
        make("mergeCHOP", "all", 0, 0, box)
        for i in range(12):
            box.op("all").inputConnectors[i].connect(box.op("k%d" % i).outputConnectors[0])
        return home

    @staticmethod
    def at(o, x, y):
        o.nodeX, o.nodeY = x, y
        return o

    def arrange(self, *args, **k):
        return self.ok("arrange", "/project1/byhand", *args, **k)

    def everything(self, home):
        """All that a person can change, without the places."""
        host = self.runtime.host
        from bridge import reading

        return {o.path: reading.state(host, o) for x in [home, home.op("box")] for o in x._kids}

    def test_a_preview_changes_nothing_and_tells_how_much_better_it_gets(self):
        home = self.made()
        before = places(home)
        v = self.arrange("--recursive", "--pictures", os.path.join(self.tmp, "pics"))
        self.assertEqual((v["applied"], places(home), [n["path"] for n in v["networks"]]), (False, before, ["/project1/byhand", "/project1/byhand/box"]))
        old, new = v["networks"][0]["before"], v["networks"][0]["after"]
        self.assertGreater(old["overlaps"] + old["backward"], 0)
        self.assertEqual((new["overlaps"], new["backward"], new["crossings"]), (0, 0, 0))
        # Twelve sources of one operator do not stand in one column.
        tall, wide = v["networks"][1]["after"]["size"][::-1]
        self.assertLess(tall, 1200)
        self.assertEqual(sorted(os.listdir(os.path.join(self.tmp, "pics"))), ["project1-byhand%s.%s.svg" % (n, k) for n in ("-box", "") for k in ("after", "before")])

    def test_it_moves_operators_and_nothing_else_and_goes_back(self):
        home = self.made()
        before, said = places(home), self.everything(home)
        v = self.arrange("--recursive", "--apply")
        self.assertEqual((v["applied"], v["moved"] > 10), (True, True))
        self.assertEqual(self.everything(home), said)
        x = {n: home.op(n).nodeX for n in "abc"}
        self.assertTrue(x["a"] < x["b"] < x["c"])
        self.assertEqual(home.op("a").nodeY, home.op("b").nodeY)
        # What is docked stays where it was beside its operator.
        self.assertEqual((home.op("code").nodeX - home.op("shade").nodeX > -500, places(home) != before), (True, True))
        # A second time there is nothing left to do.
        self.assertEqual([n["moves"] for n in self.arrange("-r", "--apply")["networks"]], [0, 0])
        self.assertTrue(all(n["in_order"] for n in self.arrange("-r")["networks"]))
        # Somebody moves one before it goes back: that one stays.
        home.op("c").nodeX += 1000
        there = home.op("c").nodeX
        w = self.ok("arrange", "--restore", v["restore"].split("'")[1])
        self.assertEqual((w["kept"], home.op("c").nodeX), (["/project1/byhand/c"], there))
        after = places(home)
        self.assertEqual({k: x for k, x in after.items() if k != "/project1/byhand/c"}, {k: x for k, x in before.items() if k != "/project1/byhand/c"})
        self.assertEqual(self.everything(home), said)

    def test_what_people_keep_in_order_stays(self):
        home = td.op("/project1").create("baseCOMP", "byhand")
        # Closer than `tdl` would put them, and on a grid of their own.
        rows = [self.at(home.create("nullCHOP", "n%d" % i), 7 + 180 * (i % 4), -120 * (i // 4)) for i in range(8)]
        for a, b in zip(rows, rows[1:]):
            if a.nodeY == b.nodeY:
                b.inputConnectors[0].connect(a.outputConnectors[0])
        before = places(home)
        v = self.arrange("--apply")
        self.assertEqual((v["networks"][0]["in_order"], v["applied"], places(home)), (True, False, before))

    def test_one_that_moved_since_it_was_seen_stays(self):
        home = self.made()
        networks = sys.modules["tdl_bridge_live.networks"]
        real = networks.read
        self.addCleanup(setattr, networks, "read", real)

        def late(*a):
            v = real(*a)
            home.op("b").nodeX = 4321
            return v

        networks.read = late
        v = self.arrange("--apply")
        self.assertEqual((v["kept"], home.op("b").nodeX), (["/project1/byhand/b"], 4321))

    def test_annotations_go_around_what_stands_in_them(self):
        home = self.made()
        note = home.create("annotateCOMP", "about")
        note.nodeX, note.nodeY, note.nodeWidth, note.nodeHeight = 440, -100, 700, 400
        self.arrange("--apply")
        inside = lambda o: note.nodeX <= o.nodeX and o.nodeX + 130 <= note.nodeX + note.nodeWidth and note.nodeY <= o.nodeY and o.nodeY + 90 <= note.nodeY + note.nodeHeight  # noqa: E731
        self.assertEqual({n: inside(home.op(n)) for n in ("a", "b", "c", "shade")}, {"a": True, "b": True, "c": False, "shade": False})

    def test_what_reads_places_and_what_follows_a_master_is_left_alone(self):
        home = self.made()
        home.op("b").par.gain.expr = "me.nodeX / 100"
        v = self.arrange()
        self.assertIn("b may read the places", v["networks"][0]["left_alone"])
        self.assertIn("moves", self.arrange("--force")["networks"][0])
        home.op("b").par.gain.val = 1.0
        twin = home.create("baseCOMP", "twin")
        twin.create("nullCHOP", "x")
        twin.par.clone.val, twin.par.enablecloning.val = "box", True
        self.assertEqual(list(self.arrange("-r")["not_entered"]), ["/project1/byhand/twin"])
        self.assertEqual(len(self.arrange()["networks"]), 1)

    def test_it_needs_no_project_but_an_address(self):
        self.made()
        elsewhere = os.path.join(self.tmp, "elsewhere")
        os.mkdir(elsewhere)
        url = "http://%s/mcp" % self.runtime.listener.authority
        v = self.ok("arrange", "/project1/byhand", "--apply", "--url", url, "--project", elsewhere)
        self.assertTrue(v["applied"])
        self.fails(2, "there is no component /nowhere", "arrange", "/nowhere", "--url", url)
        # A project can forbid writes. An address that a person names is said on purpose.
        self.edit_file("tdl.toml", "mutations = true", "mutations = false")
        self.fails(2, "writes are disabled", "arrange", "/project1/byhand", "-r", "--apply")

    def test_an_older_bridge_is_named(self):
        self.made()
        tools = sys.modules["tdl_bridge_live.protocol"].TOOLS
        new = {k: tools.pop(k) for k in ("tdl_networks", "tdl_move")}
        self.addCleanup(tools.update, new)
        self.fails(4, "needs version 3.1.0", "arrange", "/project1/byhand")


class Kept(Rig):
    TEXT = """(let [; First. It says more.
        a (td/constantCHOP :id "a") b (td/mathCHOP :id "b" :inputs [a]) c (td/nullCHOP :id "c" :inputs [b])%s]
    (outputs :v c%s))"""

    def test_sending_leaves_a_network_alone_in_which_a_person_moved_something(self):
        self.source(self.TEXT % ("", ""))
        self.ok("send")
        at = lambda: {o.name: (o.nodeX, o.nodeY) for o in self.inside()}  # noqa: E731
        first = at()
        self.op("b").nodeX, self.op("b").nodeY = 700, 900
        moved = at()
        self.source(self.TEXT % (' d (td/nullCHOP :id "d" :inputs [b])', " :d d"))
        self.ok("send")
        now = at()
        self.assertEqual({n: now[n] for n in "abc"}, moved)
        # The new one stands beside what it reads, and covers nothing.
        self.assertEqual(now["d"], (900, 900))
        # That stays so with the next change, also after another edit by hand.
        self.source(self.TEXT % (' d (td/nullCHOP :id "d" :inputs [b]) e (td/nullCHOP :id "e" :inputs [b])', " :d d :e e"))
        self.ok("send")
        self.assertEqual({n: at()[n] for n in "abcd"}, now)
        self.assertEqual(len(set(at().values())), 5)
        note = next(o for o in self.op()._kids if o.utility)
        self.assertTrue(note.nodeX <= first["a"][0] and note.nodeY + note.nodeHeight >= 990)
        # Whoever asks for order gets it.
        self.ok("layout")
        self.assertEqual(self.op("b").nodeY, self.op("a").nodeY)
        self.assertNotEqual(at()["b"], (700, 900))
        self.settled()

    def test_without_an_edit_a_new_operator_sorts_the_network(self):
        self.source(self.TEXT % ("", ""))
        self.ok("send")
        self.source(self.TEXT % (' d (td/nullCHOP :id "d" :inputs [c])', " :d d"))
        self.ok("send")
        x = [self.op(n).nodeX for n in "abcd"]
        self.assertEqual((x, len({self.op(n).nodeY for n in "abcd"})), (sorted(x), 1))

    def test_what_is_docked_goes_along_and_covers_nothing(self):
        self.source('(let [g (td/glslTOP :id "g") h (td/glslTOP :id "h") m (td/compositeTOP :id "m" :inputs [g h])] (outputs :v m))')
        self.ok("send")
        docked = lambda: {n: [(d.name, d.nodeX - self.op(n).nodeX, d.nodeY - self.op(n).nodeY) for d in self.op(n).docked] for n in "gh"}  # noqa: E731
        self.assertTrue(docked()["g"], "the stand-in docks something at a shader")
        before = docked()
        self.ok("layout")
        self.assertEqual(docked(), before)
        all_ = [(o.nodeX, o.nodeY) for o in self.op()._kids if not o.utility]
        self.assertTrue(all(abs(a[0] - b[0]) >= 130 or abs(a[1] - b[1]) >= 90 for i, a in enumerate(all_) for b in all_[:i]), all_)


if __name__ == "__main__":
    unittest.main()
