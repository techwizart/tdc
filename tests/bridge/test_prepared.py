"""The plan between the checks and the write: complete, unchangeable, and nothing at all when a check says no."""
import ast
import copy
import dataclasses
import json
import os
import unittest
from unittest import mock

from rig import PROJECT, ROOT, SANDBOX, Rig, fake_td, td  # isort: skip
from bridge import apply, canon, execute, feasible, form, settings, snapshot  # isort: skip

PROGRAM = """(module stage)
(extern shade :kind :glsl-pixel :operator :glslTOP :asset "shade.frag" :inputs [TOP] :outputs [TOP] :uniforms {} :alpha :opaque :color-space :linear
  :resolution :input0 :reason "test")
(defpatch main []
  (let [a (td/constantCHOP :id "a" :const0value %s)
        b (td/constantCHOP :id "b" :const0value 2.0)
        x (td/mathCHOP :id "%s" :inputs [%s] :gain 4.0)
        sum (td/mergeCHOP :id "sum" :inputs [%s])
        size (td/constantTOP :id "size")]
    (outputs :s sum :x x :v (shade size :id "look"))))
"""
SHADE = "out vec4 c;\nvoid main() { c = vec4(%s); }\n"


def parts(v):
    """Every container in a value, with itself."""
    yield v
    inside = [getattr(v, f.name) for f in dataclasses.fields(v)] if dataclasses.is_dataclass(v) else v.values() if isinstance(v, dict) else v
    for x in inside if isinstance(inside, (list, tuple, set, frozenset)) or isinstance(v, dict) else ():
        yield from parts(x)


def scribble(v):
    """Changes every container that can be changed."""
    for x in list(parts(v)):
        if type(x) in (dict, list, set):
            x.clear()
            x.update(zz="zz") if type(x) is dict else x.append("zz") if type(x) is list else x.add("zz")


class Prepared(Rig):
    def setUp(self):
        super().setUp()
        self.host, self.limits, self.notes = self.runtime.host, self.runtime.settings.limits, []

    def request(self, *more):
        """The plan of the client for the program as it is, as the bridge receives it."""
        self.plan(*more)
        with open(self.change, encoding="utf-8") as f:
            return json.load(f)["plan"]

    def second(self):
        """A plan that makes, changes, wires and removes."""
        self.write_file("shade.frag", SHADE % 1.0)
        self.write_file("src/main.tdl", PROGRAM % (1.0, "old", "a", "a b"))
        self.sync()
        self.write_file("shade.frag", SHADE % 0.5)
        self.write_file("src/main.tdl", PROGRAM % (5.0, "new", "b", "b x"))
        plan = self.request("--approve", "delete:main/old")
        self.assertEqual({o["kind"] for o in plan["operations"]}, {"CreateNode", "SetParam", "SetContent", "SetInput", "DeleteNode"})
        return plan

    def prepare_(self, plan):
        scope = settings.Scope(plan["project"], plan["root"])
        return feasible.prepare(self.host, scope, plan, snapshot.build(self.host, scope, self.limits))

    def write(self, ready):
        receipt = lambda outcome, results, **more: dict({"outcome": outcome, "results": results}, **more)  # noqa: E731
        return execute.Execution(self.host, self.limits, ready, receipt, lambda *a: self.notes.append(json.loads(canon.dumps(a)))).run()

    def test_the_write_needs_nothing_else(self):
        with open(os.path.join(ROOT, "bridge", "execute.py"), encoding="utf-8") as f:
            imports = [n for n in ast.walk(ast.parse(f.read())) if isinstance(n, ast.ImportFrom)]
        self.assertNotIn("feasible", [n.module for n in imports] + [a.name for n in imports for a in n.names])
        one = {"mode": "constant", "value": 3.0}
        op = {"kind": "CreateNode", "id": "main/k", "name": "k", "expected_type": "constantCHOP", "position": [10, 20], "inputs": [], "params": {}, "content": None}
        ready = form.PreparedPlan(
            scope=settings.Scope(PROJECT, SANDBOX), steps=(form.Step(form.fixed(op), params=form.fixed({"const0value": one})),),
            result=form.fixed({"main/k": {"name": "k", "par.const0value": one}}), removed=form.fixed([]), names=form.fixed({}), handles=form.fixed({}),
            replaced=frozenset(), approvals=frozenset(), files=frozenset(), bystanders=form.fixed({}),
        )  # fmt: skip
        r = self.write(ready)
        self.assertEqual((r["outcome"], [x["id"] for x in r["results"]]), ("applied", ["main/k"]))
        self.assertEqual((self.op("k").par.const0value.val, self.op("k").nodeX), (3.0, 10))

    def test_nothing_in_it_can_be_changed(self):
        ready, count = self.prepare_(self.second()), 0
        for f in dataclasses.fields(ready):
            with self.assertRaises(dataclasses.FrozenInstanceError):
                setattr(ready, f.name, None)
        for x in parts(ready):
            count += 1
            if isinstance(x, dict):
                tries = [lambda: x.update(a=1), lambda: x.__setitem__("a", 1), lambda: x.pop("a", 1), x.clear, x.popitem, lambda: x.setdefault("a"), lambda: x.__ior__({"a": 1}),
                         lambda: x.__delitem__("a")]  # fmt: skip
            elif isinstance(x, list):
                tries = [lambda: x.append(1), lambda: x.extend([1]), lambda: x.insert(0, 1), x.clear, x.pop, x.sort, x.reverse, lambda: x.remove(1), lambda: x.__iadd__([1]),
                         lambda: x.__imul__(2), lambda: x.__setitem__(slice(0), [1]), lambda: x.__delitem__(slice(0))]  # fmt: skip
            else:
                self.assertTrue(isinstance(x, (str, int, float, bool, type(None), tuple, frozenset, form.Step, form.PreparedPlan, settings.Scope)), type(x))
                continue
            for change in tries:
                self.assertRaises(TypeError, change)
        self.assertGreater(count, 100)

    def test_later_changes_of_the_request_and_of_the_checks_reach_nothing(self):
        plan, checks = self.second(), []

        class Seen(feasible.Check):
            def __init__(self, *a):
                super().__init__(*a)
                checks.append(self)

        with mock.patch.object(feasible, "Check", Seen):
            ready = self.prepare_(plan)
        # JSON that nobody can change is the same JSON.
        self.assertEqual(canon.canonical([s.op for s in ready.steps]), canon.canonical(plan["operations"]))
        self.assertEqual(json.dumps(ready.result), json.dumps(plan["result"]))
        before = repr(ready)
        scribble(plan)
        for v in vars(checks[0]).values():
            if v is not self.host:
                scribble(vars(v) if hasattr(v, "owned") else v)
        self.assertEqual((checks[0].work, "operations" in plan), (["zz"], False))
        self.assertEqual(repr(ready), before)
        r = self.write(ready)
        self.assertEqual((r["outcome"], r.get("mismatches"), r.get("side_effects")), ("applied", None, None))
        self.assertEqual((self.op("a").par.const0value.val, self.op("new").par.gain.val, self.op("old")), (5.0, 4.0, None))
        self.assertIn(SHADE % 0.5, [o.text for o in self.inside() if o.isDAT])
        self.assertEqual([w[0].name for w in self.op("sum")._row()], ["b", "new"])
        # What goes into the journal and to the client is plain JSON.
        self.assertEqual([n[2] for n in self.notes if n[1] == "done"], json.loads(canon.dumps(r["results"])))

    def test_a_refused_plan_yields_none_and_changes_nothing(self):
        plan = self.second()
        look = lambda: [(o.path, o.id, json.dumps(o.storage), o.text if o.isDAT else None, [str(p.val) for p in o.pars("*")]) for o in td.everything() if o.path.startswith(SANDBOX)]  # noqa: E731
        last = len(plan["operations"]) - 1
        cases = [
            ("E731", lambda p: p["approvals"].clear()), ("E731", lambda p: p["operations"][0].update(name="a")), ("E701", lambda p: p["operations"].reverse()),
            ("E710", lambda p: next(o for o in p["operations"] if o["kind"] == "SetParam").update(before=9.0)), ("E731", lambda p: p["operations"][last].update(name="b")),
            ("E701", lambda p: p["result"].update({"main/zz": {}})), ("E302", lambda p: p["operations"][0]["params"].update(zz={"mode": "constant", "value": 1})),
            # One operator goes twice, or the plan promises something of one that goes.
            ("E701", lambda p: p["operations"].append(dict(p["operations"][last]))), ("E701", lambda p: p["result"].update({"main/old": {}})),
        ]  # fmt: skip
        self.prepare_(plan)
        before = look()
        with mock.patch.object(execute.Execution, "run", side_effect=AssertionError("written")):
            for k, (code, spoil) in enumerate(cases):
                bad = copy.deepcopy(plan)
                spoil(bad)
                with self.assertRaises(form.Denied, msg=str(k)) as e:
                    self.prepare_(bad)
                self.assertEqual(e.exception.code, code, k)
                bad["approvals_required"] = []
                a = {"protocol": "tdl.host/1", "request_id": "r%d" % k, "plan_hash": canon.digest(bad), "plan": bad}
                a.update({key: bad[key] for key in ("session", "project", "root", "target", "base_revision")})
                r = apply.Applier(self.host, self.runtime.settings, self.runtime.journal).run(a)
                self.assertEqual((r["outcome"], r["code"], r["results"]), ("refused", code, []), k)
        self.assertEqual(look(), before)


class Storage(unittest.TestCase):
    def test_the_stand_in_takes_only_plain_values_into_storage(self):
        for v in (form.fixed({"a": 1}), {"a": form.fixed([1])}, [form.fixed({})], {1, 2}):
            with self.assertRaises(TypeError):
                fake_td.plain(v)
        fake_td.plain({"a": [1, 2.5, None, True, ("x",)]})


if __name__ == "__main__":
    unittest.main()
