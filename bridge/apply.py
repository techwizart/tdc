"""Conditional execution of one exact plan on the main thread: check everything, write, read back, record."""
import ast
import posixpath
import re

from . import canon, snapshot
from .introspect import CONTROLS, EMPTY, FLAG, INITIAL, ROOT, SWITCHES, TOX, block, controls, gift, load_token, tox, unchecked
from .settings import Scope, SettingsError, folder, valid_path

PLAN = "tdl.plan/1"
EXTERNAL = "external:"
# End of the logical id of a component whose contents belong to the program.
INSIDE = "/@"
PLAN_KEYS = {
    "format": str, "root": str, "project": str, "session": str, "build": str, "target": str, "policy": str, "base_revision": str,
    "synthetic_identity": bool, "root_object": (dict, type(None)), "intent": str, "operations": list, "preconditions": dict, "state": dict,
    "approvals_required": list, "approvals": list, "pulses": list, "notes": list, "result": dict, "removed": list,
}  # fmt: skip
OP_KEYS = {
    "CreateNode": {"id": str, "name": str, "expected_type": str, "position": list, "inputs": list, "params": dict, "content": (str, type(None))},
    "RenameNode": {"id": str, "expected_type": str, "before": str, "after": str},
    "SetParam": {"id": str, "expected_type": str, "field": str, "mode": str, "before": object, "after": object},
    "SetInput": {"id": str, "expected_type": str, "slot": int, "before": object, "after": object},
    "SetContent": {"id": str, "expected_type": str, "before": (str, type(None)), "after": str},
    "DeleteNode": {"id": str, "expected_type": str, "name": str},
}  # fmt: skip


def relative(at, name):
    """How the operator named `at` calls another one, both named from the root."""
    return name if name.startswith("/") or not folder(at) else posixpath.relpath("/" + name, "/" + folder(at))


def call(at, name):
    """How code in the operator named `at` calls another one. A component around it is its parent. The same as `graph::call`."""
    up = at.count("/") + 1 if name == ROOT else at.count("/") - name.count("/") if at.startswith(name + "/") else 0
    return "op('%s')" % relative(at, name) if not up else "parent()" if up == 1 else "parent(%d)" % up


class Denied(Exception):
    """A request that must not run. `code` is a diagnostic code of the client."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


class Unresolved(RuntimeError):
    """The request is known but has no final receipt. Its outcome must stay open for the client."""


def _shape(v, keys, where, optional=()):
    if not isinstance(v, dict):
        raise Denied("E701", "%s is not an object" % where)
    for k, t in keys.items():
        if k not in v or not isinstance(v[k], t) or t is int and isinstance(v[k], bool):
            raise Denied("E701", "%s has no usable `%s`" % (where, k))
    unknown = set(v) - set(keys) - set(optional)
    if unknown:
        raise Denied("E701", "%s has the unknown field `%s`" % (where, sorted(unknown)[0]))


def writable(param, style, driver):
    """What this host can write at all: constants, defaults, expressions and binds. Events are not values."""
    mode, text = driver.get("mode"), driver.get("expr")
    if style in ("Pulse", "Header"):
        raise Denied("E610", "`%s` is an event; events are never sent by a plan" % param)
    if style == "Sequence" and mode != "default":
        raise Denied("E302", "`%s` counts the numbered blocks, which is done for you; write only the blocks" % param)
    if mode == "export":
        raise Denied("E702", "TouchDesigner has no parameter assignment for a channel export (`%s`); read the channel in an expression" % param)
    if mode not in ("constant", "default", "expression", "bind"):
        raise Denied("E702", "`%s` has a driver that this host cannot write: %s" % (param, mode))
    if mode in ("expression", "bind"):
        try:
            ast.parse(text, mode="eval")
        except (SyntaxError, ValueError, TypeError, RecursionError, MemoryError):
            raise Denied("E210", "`%s` does not get a valid expression: %r" % (param, text)) from None


def join(mode, p):
    """Driver value from the two halves of a SetParam operation, as in `plan.rs`."""
    if mode == "constant":
        return {"mode": mode, "value": p}
    if mode == "references":
        return {"mode": mode, "targets": p}
    if mode == "reference":
        return {"mode": mode, "target": p}
    if mode == "expression":
        return {"mode": mode, "expr": p}
    if mode == "bind":
        return {"mode": mode, "target": p["target"], "param": p["param"]} if isinstance(p, dict) and set(p) == {"target", "param"} else {"mode": "?"}
    if mode == "export":
        return {"mode": mode, "source": p.get("source"), "channel": p.get("channel")} if isinstance(p, dict) else {"mode": "?"}
    if mode == "opaque":
        return {"mode": mode, "raw": p}
    return {"mode": mode}


class Applier:
    def __init__(self, host, settings, journal):
        self.host, self.settings, self.journal = host, settings, journal
        self.busy = False

    # ---- names

    @staticmethod
    def _name(names, i):
        if isinstance(i, str) and i.startswith(EXTERNAL):
            return i[len(EXTERNAL):]
        if not isinstance(i, str) or i not in names:
            raise Denied("E701", "the plan refers to %r, which it does not define" % (i,))
        return names[i]

    def _physical(self, v, names, at):
        """Host form of a logical driver of the operator named `at`, as `snapshot::physical_at` prints it."""
        mode = v.get("mode") if isinstance(v, dict) else None
        if mode == "reference":
            return {"mode": "constant", "value": self._name(names, v.get("target"))}
        if mode == "references":
            if not isinstance(v.get("targets"), list) or not 1 < len(v["targets"]) <= 1000:
                raise Denied("E701", "malformed list of operators %r" % (v,))
            return {"mode": "constant", "value": " ".join(self._name(names, t) for t in v["targets"])}
        if mode == "bind":
            return {"mode": "bind", "expr": "%s.par.%s" % (call(at, self._name(names, v.get("target"))), v.get("param"))}
        if mode == "export":
            return {"mode": "export", "source": self._name(names, v.get("source")), "channel": v.get("channel")}
        if mode == "opaque":
            return v.get("raw")
        return v

    def _wire(self, v, names):
        if v is None:
            return None
        if not isinstance(v, dict) or set(v) != {"src", "out"} or type(v["out"]) is not int or not 0 <= v["out"] < 1000:
            raise Denied("E701", "malformed wire %r" % (v,))
        return {"src": self._name(names, v["src"]), "out": v["out"]}

    def _plain(self, scope, v):
        """Operator paths inside the root read as plain names."""
        if isinstance(v, dict) and v.get("mode") == "constant" and isinstance(v.get("value"), str) and v["value"].startswith(scope.root + "/"):
            return {"mode": "constant", "value": v["value"][len(scope.root) + 1:]}
        return v

    @staticmethod
    def _words(scope, v):
        """The operators of a list, however a person typed the spaces and paths."""
        at = scope.root + "/"
        text = v.get("value") if isinstance(v, dict) and v.get("mode") == "constant" else None
        return [w[len(at):] if w.startswith(at) else w for w in text.split()] if isinstance(text, str) else None

    def _holds(self, scope, obj, key, want, names):
        """Whether a field of an observed operator equals a logical value of the plan."""
        if key == "class" or key == "name":
            return canon.same(obj[key], want)
        if key == "content":
            return canon.same(obj["content"], want)
        if key.startswith("in."):
            slot = int(key[3:])
            have = obj["inputs"][slot] if slot < len(obj["inputs"]) else None
            return canon.same(have, self._wire(want, names))
        have = obj["params"].get(key[4:])
        if have is None and key[4:].startswith(FLAG) and key[4 + len(FLAG):] in obj.get("flags", {}):
            have = {"mode": "constant", "value": obj["flags"][key[4 + len(FLAG):]]}
        if have is None:
            have = {"mode": "default"} if obj["defaults_observed"] else None
        physical = self._physical(want, names, obj["name"])
        if isinstance(want, dict) and want.get("mode") == "references":
            return self._words(scope, have) == self._words(scope, physical)
        return canon.same(self._plain(scope, have), self._plain(scope, physical))

    # ---- entry

    def run(self, a):
        """Receipt for one apply request. Raises only when the outcome must be treated as unknown."""
        rid, plan_hash, session, plan = a["request_id"], a["plan_hash"], a["session"], a["plan"]

        def receipt(outcome, results, **more):
            return dict({"request_id": rid, "plan_hash": plan_hash, "outcome": outcome, "results": results}, **more)

        def refuse(e):
            return receipt("refused", [], code=e.code, message=str(e))

        if not re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", rid) or not re.fullmatch(r"[0-9a-f]{64}", plan_hash):
            return refuse(Denied("E701", "malformed request id or hash"))
        ops = plan.get("operations")
        count = len(ops) if isinstance(ops, list) else 0
        if session != self.host.session:
            row = self.journal.find(session, rid)
            if row is None:
                return refuse(Denied("E712", "the session has ended; take a new snapshot"))
        else:
            fresh, row = self.journal.begin(session, rid, plan_hash, str(a["project"]), str(a["root"]), count)
            if fresh:
                row = None
        if row is not None:
            if row["plan_hash"] != plan_hash:
                return refuse(Denied("E711", "request id %s was used for another plan" % rid))
            if row["receipt"]:
                return canon.loads(row["receipt"])
            if row["state"] == "canceled":
                return refuse(Denied("E710", "this request was declared not applied and can no longer run"))
            raise Unresolved("request %s has no final result; ask for its status" % rid)
        if self.busy:
            r = refuse(Denied("E720", "another plan is being applied"))
            self.journal.finish(session, rid, "refused", r)
            return r
        self.busy = True
        try:
            try:
                work = self._check(a, plan)
            except Denied as e:
                r = refuse(e)
            except Exception as e:  # noqa: BLE001 - nothing was written yet
                r = refuse(Denied("E701", "the checks failed: %s: %s" % (type(e).__name__, e)))
            else:
                r = self._write(work, plan, session, rid, receipt)
            self.journal.finish(session, rid, r["outcome"], r)
            return r
        finally:
            self.busy = False

    # ---- checks, without any change to the project

    def _check(self, a, plan):
        limits, host = self.settings.limits, self.host
        _shape(plan, PLAN_KEYS, "the plan")
        if plan["format"] != PLAN or a["protocol"] != "tdl.host/1":
            raise Denied("E701", "unsupported plan format or protocol")
        if canon.digest(plan) != a["plan_hash"]:
            raise Denied("E710", "the plan does not match its hash")
        for k in ("session", "project", "root", "target", "base_revision"):
            if plan[k] != a[k]:
                raise Denied("E712", "the request and the plan name a different %s" % k)
        try:
            scope = Scope(plan["project"], plan["root"])
        except SettingsError as e:
            raise Denied("E712", str(e)) from None
        facts = host.facts()
        if plan["build"] != facts["build"]:
            raise Denied("E401", "this host is build %s, the plan was made for %s" % (facts["build"], plan["build"]))
        if plan["synthetic_identity"]:
            raise Denied("E712", "the plan was made from a document")
        ops = plan["operations"]
        if not ops:
            raise Denied("E801", "the plan has no operations")
        if len(ops) > limits["operations"]:
            raise Denied("E701", "the plan has %d operations, the limit is %d" % (len(ops), limits["operations"]))
        for i, o in enumerate(ops):
            kind = o.get("kind") if isinstance(o, dict) else None
            if kind not in OP_KEYS:
                raise Denied("E701", "operation %d has an unknown kind" % i)
            _shape({k: v for k, v in o.items() if k != "kind"}, OP_KEYS[kind], "operation %d" % i, ("before_mode",) if kind == "SetParam" else ())
        missing = set(plan["approvals_required"]) - set(plan["approvals"])
        if missing:
            raise Denied("E731", "the plan needs the approval `%s`" % sorted(missing)[0])
        problem = host.root_problem(scope)
        if problem:
            raise Denied("E712", "%s %s" % (scope.root, problem))

        view = snapshot.build(host, scope, limits)
        if plan["root_object"] != view.snapshot["root_object"]:
            raise Denied("E712", "the managed component is another object now")
        for i, p in plan["preconditions"].items():
            o = view.owned.get(i)
            if o is None or not isinstance(p, dict) or {k: p.get(k) for k in ("name", "class", "handle", "owner")} != {
                "name": o["name"], "class": o["class"], "handle": o["handle"], "owner": o["owner"],
            }:  # fmt: skip
                raise Denied("E712", "%s is not the operator that was planned for" % i)
            if p.get("inside") is not None and p["inside"] != o.get("inside"):
                raise Denied("E710", "somebody added or removed operators inside %s after planning, and they would be lost" % o["name"])
        if view.revision != plan["base_revision"]:
            raise Denied("E710", "the network changed after planning")
        return self._feasible(scope, plan, ops, view)

    def _feasible(self, scope, plan, ops, view):
        host = self.host
        now, final = view.names(), view.names()
        taken = set(view.objects) | set(view.utilities)
        shapes, created, renamed, order = {}, {}, {}, []
        rank = {k: i for i, k in enumerate(("CreateNode", "SetParam", "SetContent", "SetInput", "RenameNode", "DeleteNode"))}
        for o in ops:
            order.append(rank[o["kind"]])
            i, kind = o["id"], o["kind"]
            if kind == "CreateNode":
                name = o["name"]
                # The id says which component holds the operator. That component comes earlier in the plan or exists.
                home = i.rpartition("/@/")
                if folder(name) != (final.get(home[0] + "/@") if home[1] else ""):
                    raise Denied("E731", "%s cannot be created: its component does not exist" % name)
                root = i.count("/") == 1 and i.endswith(INSIDE)
                if root != (name == ROOT) or not root and not valid_path(name) or name in taken or i in now or i in created or not i or i.startswith(EXTERNAL):
                    raise Denied("E731", "%s cannot be created: the name or the id is taken or not usable" % name)
                if len(o["position"]) != 2 or not all(type(x) is int and abs(x) < 10**6 for x in o["position"]):
                    raise Denied("E701", "%s has no usable position" % name)
                taken.add(name)
                created[i] = o
                final[i] = name
                shapes[i] = None
                continue
            obj = view.owned.get(i)
            if obj is None or i not in plan["preconditions"]:
                raise Denied("E712", "%s is not a managed operator, or the plan does not say which one it means" % i)
            if obj["class"] != o["expected_type"]:
                raise Denied("E712", "%s is a %s" % (i, obj["class"]))
            if kind == "RenameNode":
                if o["before"] != final[i] or not valid_path(o["after"]) or o["after"] in taken or folder(o["after"]) != folder(o["before"]):
                    raise Denied("E731", "%s cannot be renamed to %s" % (o["before"], o["after"]))
                if any(n.startswith(obj["name"] + "/") for n in view.objects):
                    raise Denied("E731", "%s is a component with operators; rename it in TouchDesigner" % obj["name"])
                users = None if view.references is None else sorted(view.references[obj["name"]])
                if users is None or users:
                    raise Denied("E731", "renaming %s could break %s" % (obj["name"], "unknown users" if users is None else ", ".join(users[:5])))
                taken.discard(o["before"])
                taken.add(o["after"])
                final[i] = renamed[i] = o["after"]
        if order != sorted(order):
            raise Denied("E701", "the operations are not in the order of the protocol")
        files, replaced = self._files(plan, ops, view)
        mine = {o["name"] for o in view.owned.values()}
        # Everything about classes is learned before the first change.
        for i, o in created.items():
            try:
                shapes[i] = self._shape_of(files[i]) if i in files else host.probe(o["expected_type"])
            except RuntimeError as e:
                raise Denied("E702", str(e)) from None
        for i in sorted(replaced):
            try:
                problem, needs = host.upgrade_needs(scope, now[i], i, files[i]["sha256"], self._values(plan["result"].get(i)), view.controls, mine)
            except RuntimeError as e:
                raise Denied("E702", str(e)) from None
            if problem:
                raise Denied("E731", problem)
            missing = sorted(set(needs) - set(plan["approvals"]))
            if missing:
                raise Denied("E731", "the plan needs the approval `%s`" % missing[0])
            shapes[i] = self._shape_of(files[i])
        # A new component may bring operators of its own, whose names are taken then.
        homes = {o["name"]: i for i, o in created.items() if i.endswith(INSIDE)}
        for o in created.values():
            home = homes.get(folder(o["name"]))
            home = None if home and INITIAL in created[home]["params"] else home
            brings = [x.split(" ")[0] for x in (shapes[home]["inside"] or [0])[1:]] if home else []
            if o["name"].rpartition("/")[2] in brings:
                raise Denied("E731", "%s cannot be created: TouchDesigner puts an operator of that name into a new %s; give yours another :id"
                             % (o["name"], created[home]["expected_type"]))  # fmt: skip
        everyone = dict(now, **{i: o["name"] for i, o in created.items()})
        present = (set(view.objects) | set(everyone.values()) | set(final.values()))

        def shape(i):
            if i not in shapes:
                shapes[i] = host.shape(scope, now[i])
            return shapes[i]

        def param(i, field, logical):
            if field == CONTROLS and i.endswith(INSIDE):
                if logical.get("mode") == "constant":
                    try:
                        controls(logical.get("value"))
                    except ValueError as e:
                        raise Denied("E701", "%s: %s" % (everyone[i], e)) from None
                elif logical.get("mode") != "default":
                    raise Denied("E702", "the controls of %s are a list or nothing" % everyone[i])
                text = logical.get("value") if logical.get("mode") == "constant" else None
                problem, needs = host.control_needs(scope, everyone[i], i, text, view.controls)
                if problem:
                    raise Denied("E731", problem)
                missing = sorted(set(needs) - set(plan["approvals"]))
                if missing:
                    raise Denied("E731", "the plan needs the approval `%s`" % missing[0])
                return logical
            if field == TOX:
                if i not in files:
                    raise Denied("E701", "%s cannot come from %r" % (everyone[i], logical))
                return logical
            if field == INITIAL:
                if not i.endswith(INSIDE) or everyone[i] == ROOT or logical != {"mode": "constant", "value": EMPTY}:
                    raise Denied("E701", "%s cannot be brought to %r" % (everyone[i], logical))
                return logical
            if field.startswith(FLAG):
                flag, value = field[len(FLAG):], logical.get("value")
                if flag not in SWITCHES or everyone[i] == ROOT or logical.get("mode") != "constant" or not isinstance(value, bool):
                    raise Denied("E701", "%s has no such switch: %s" % (everyone[i], field))
                kind = files[i]["base"] if i in files else created[i]["expected_type"] if i in created else host.child(scope, now[i]).OPType
                try:
                    good = flag in host.switches(kind)
                except RuntimeError as e:
                    raise Denied("E702", str(e)) from None
                if not good:
                    raise Denied("E302", "%s: this TouchDesigner cannot switch the flag %s of a %s" % (everyone[i], flag, kind))
                return logical
            info = shape(i)["params"].get(field)
            later = None if info else block(shape(i)["sequences"], field)
            if later:
                info = shape(i)["params"].get(later[2])
            if info is None:
                raise Denied("E302", "%s has no parameter %s in this TouchDesigner" % (everyone[i], field))
            v = self._physical(logical, everyone, everyone[i])
            writable(field, info["style"], v)
            if info["read_only"]:
                raise Denied("E731", "%s.%s is read-only" % (everyone[i], field))
            if v["mode"] == "constant":
                x, kind = v.get("value"), info["kind"]
                number = isinstance(x, (int, float)) and not isinstance(x, bool)
                good = {
                    "bool": isinstance(x, bool), "number": number, "int": number and float(x).is_integer(), "other": number or isinstance(x, str),
                    "menu": isinstance(x, str) and x in (info["menu"] or []), "op": isinstance(x, str), "string": isinstance(x, str),
                }[kind]  # fmt: skip
                if good and number and i in files:
                    told = host.probe_tox(files[i]["sha256"])["about"]["interface"]["params"].get(field) or {}
                    low, high = told.get("range") or (None, None)
                    good = (low is None or x >= low) and (high is None or x <= high)
                if not good:
                    raise Denied("E210", "%s.%s does not take the value %r" % (everyone[i], field, x))
                for name in x.split() if logical.get("mode") in ("reference", "references") else ():
                    if kind != "op" or name not in present and name.split("/")[0] not in present:
                        raise Denied("E731", "%s.%s cannot refer to %s" % (everyone[i], field, name))
            return v

        inputs = {n: list(o["inputs"]) for n, o in view.objects.items()}
        by_name = {v: k for k, v in everyone.items()}
        # A component of the program gets its connectors from the operators in it, which this plan may still change.
        open_ = {n for n, i in by_name.items() if i.endswith(INSIDE)}

        def wire(i, slot, v):
            w = self._wire(v, everyone)
            if not 0 <= slot < (1000 if everyone[i] in open_ else min(shape(i)["max_inputs"], 1000)):
                raise Denied("E731", "%s has no input %d" % (everyone[i], slot))
            if w is None:
                return None
            if w["src"] not in present or folder(w["src"]) != folder(everyone[i]):
                raise Denied("E731", "input %d of %s names %s, which is not in the same network" % (slot, everyone[i], w["src"]))
            src = by_name.get(w["src"])
            s = shape(src) if src is not None else host.shape(scope, w["src"])
            component = lambda k, n: (created[k]["expected_type"] if k in created else view.objects[n]["class"]).endswith("COMP")  # noqa: E731
            if s["family"] != shape(i)["family"] and not component(i, everyone[i]) and not component(src, w["src"]):
                raise Denied("E320", "%s cannot feed %s: %s into %s" % (w["src"], everyone[i], s["family"], shape(i)["family"]))
            if w["src"] not in open_ and w["out"] >= s["outputs"]:
                raise Denied("E731", "%s has no output %d" % (w["src"], w["out"]))
            return w

        # A new version gets all values and wires of the program again, also those that this plan does not change.
        for i in sorted(replaced):
            for k, v in plan["result"][i].items():
                if k.startswith("in."):
                    wire(i, int(k[3:]), v)
                elif k in self._values(plan["result"][i]):
                    param(i, k[4:], v)
        work, emptied = [], set()
        for o in ops:
            i, kind = o["id"], o["kind"]
            if kind == "CreateNode":
                row = [wire(i, k, v) for k, v in enumerate(o["inputs"])]
                inputs[o["name"]] = row
                text = o["content"]
                if text is not None:
                    if o["expected_type"] != "textDAT":
                        raise Denied("E610", "%s cannot carry text" % o["name"])
                work.append((o, {"params": {k: param(i, k, v) for k, v in sorted(o["params"].items())}, "inputs": row}))
                continue
            obj = view.owned[i]
            if kind == "SetParam":
                if not self._holds(scope, obj, "par." + o["field"], join(o.get("before_mode", o["mode"]), o["before"]), now):
                    raise Denied("E710", "%s.%s no longer holds the planned previous value" % (i, o["field"]))
                if o["field"] == INITIAL:
                    emptied |= self._emptied(view, obj, i, plan["approvals"])
                work.append((o, {"driver": param(i, o["field"], join(o["mode"], o["after"]))}))
            elif kind == "SetInput":
                if not self._holds(scope, obj, "in.%d" % o["slot"], o["before"], now):
                    raise Denied("E710", "input %d of %s changed" % (o["slot"], i))
                row = inputs[obj["name"]]
                w = wire(i, o["slot"], o["after"])
                row.extend([None] * (o["slot"] + 1 - len(row)))
                row[o["slot"]] = w
                work.append((o, {"inputs": list(row)}))
            elif kind == "SetContent":
                if obj["class"] != "textDAT" or not canon.same(obj["content"], o["before"]):
                    raise Denied("E710", "the text of %s changed after planning" % i)
                work.append((o, {}))
            elif kind == "DeleteNode":
                if "delete:" + i not in plan["approvals"] or obj["name"] != o["name"]:
                    raise Denied("E731", "deleting %s is not approved" % i)
                if obj["consumers"] != [] or set(obj.get("opaque") or {}) - {"docked"} or len(self._along(view, obj)) != len((obj.get("opaque") or {}).get("docked", [])):
                    raise Denied("E731", "%s has users or contents that this host cannot account for" % i)
                notes = host.notes_of_people(scope, obj["name"]) if i.endswith(INSIDE) and obj["name"] != ROOT else []
                if notes:
                    raise Denied("E731", "%s holds a note that a person wrote: %s; move or delete it first" % (obj["name"], ", ".join(notes[:5])))
                work.append((o, {}))
            else:
                work.append((o, {}))
        for o in ops:
            if o["kind"] in ("CreateNode", "SetInput"):
                have, need = sum(w is not None for w in inputs[everyone[o["id"]]]), shape(o["id"])["min_inputs"]
                if have < need:
                    raise Denied("E320", "%s needs at least %d input(s), the plan gives it %d" % (everyone[o["id"]], need, have))
        gone = {o["name"] for o in ops if o["kind"] == "DeleteNode"}
        leaves = [view.owned[o["id"]] for o in ops if o["kind"] == "DeleteNode"]
        along = {n for x in leaves for n in self._along(view, x) + self._factory(view, x)} | emptied
        left = {n for n in view.objects if n not in gone and n not in along} | {o["name"] for o in created.values()}
        for n in left:
            while folder(n):
                n = folder(n)
                if n in gone:
                    raise Denied("E731", "%s still has contents that the plan does not remove" % n)
        # What goes in and out of a component is not connected as a whole. TouchDesigner looks at the operators inside.
        self._no_cycles({n: [] if n in open_ else row for n, row in inputs.items()})
        for n, row in inputs.items():
            used = {w["src"] for w in row if w} & (gone | emptied)
            if used and n not in gone | emptied:
                raise Denied("E731", "%s still reads %s" % (n, sorted(used)[0]))
        moves = {(o["id"], o["field"]) for o in ops if o["kind"] == "SetParam"}
        for i, fields in plan["result"].items():
            if i not in final or not isinstance(fields, dict):
                raise Denied("E701", "the promised result names %s, which will not exist" % i)
            # A switch that the plan leaves alone is not in the revision while no program managed it.
            for k, want in fields.items() if i in view.owned else ():
                if k.startswith("par." + FLAG) and (i, k[4:]) not in moves and not self._holds(scope, view.owned[i], k, want, now):
                    raise Denied("E710", "%s.%s changed after planning" % (i, k[4:]))
        return {"scope": scope, "view": view, "work": work, "now": now, "final": final, "renamed": renamed, "emptied": emptied, "replaced": replaced,
                "files": {f["sha256"] for f in files.values()}, "mine": mine}  # fmt: skip

    def _files(self, plan, ops, view):
        """Files that the plan takes components from, by operator, and which operators get another one. Nothing is loaded without a yes to exactly
        this file, unless one from the same file stands in the project already."""
        files, replaced, known = {}, set(), set()
        for o in view.owned.values():
            v = o["params"].get(TOX)
            if v:
                known.add(tox(v["value"])["sha256"])
        bases = {i: tox(o["params"][TOX]["value"])["base"] for i, o in view.owned.items() if TOX in o["params"]}
        for o in ops:
            if o["kind"] not in ("CreateNode", "SetParam"):
                continue
            rows = o["params"] if o["kind"] == "CreateNode" else {o["field"]: join(o["mode"], o["after"])}
            for k, v in rows.items():
                token = unchecked(bases.get(o["id"], o["expected_type"]), o["id"], k, v if isinstance(v, dict) else {})
                if token and plan["policy"] != "open":
                    raise Denied("E610", "policy `%s` does not allow %s to load a file that nobody checked" % (plan["policy"], o["id"]))
                if token and token not in plan["approvals"]:
                    raise Denied("E731", "the plan needs the approval `%s`" % token)
        for o in ops:
            v = o["params"].get(TOX) if o["kind"] == "CreateNode" else join(o["mode"], o["after"]) if o["kind"] == "SetParam" and o["field"] == TOX else None
            if v is None:
                continue
            i = o["id"]
            try:
                if not isinstance(v, dict) or v.get("mode") != "constant" or i.endswith(INSIDE):
                    raise ValueError("it is no plain value")
                files[i] = f = tox(v.get("value"))
                old = tox(view.owned[i]["params"][TOX]["value"]) if o["kind"] == "SetParam" else None
            except (ValueError, KeyError) as e:
                raise Denied("E701", "%s: %s" % (i, e)) from None
            token = load_token(f["path"], f["sha256"])
            if f["sha256"] not in known and token not in plan["approvals"]:
                raise Denied("E731", "the plan needs the approval `%s`" % token)
            if old is not None and old["sha256"] != f["sha256"]:
                replaced.add(i)
            if (old is None or i in replaced) and f["sha256"] not in self.host.files:
                raise Denied("E702", "the bridge does not have %s any more; send again" % f["path"])
        return files, replaced

    def _shape_of(self, file):
        x = self.host.probe_tox(file["sha256"])
        if x["about"]["class"] != file["base"]:
            raise RuntimeError("%s holds a %s, not a %s; learn it again" % (file["path"], x["about"]["class"], file["base"]))
        return x["shape"]

    @staticmethod
    def _values(fields):
        """Parameters among the promised fields of an operator, without switches and states."""
        return {k: v for k, v in (fields or {}).items() if k.startswith("par.") and not k.startswith("par.@")}

    @staticmethod
    def _along(view, obj):
        """Operators that TouchDesigner docked at this one and removes together with it."""
        home = folder(obj["name"])
        names = [(home + "/" if home else "") + d for d in (obj.get("opaque") or {}).get("docked", [])]
        return [n for n in names if n in view.objects and view.objects[n]["logical_id"] is None]

    @staticmethod
    def _factory(view, obj):
        """Operators that TouchDesigner put into this component when it was made, and that nobody changed or uses. They go with it."""
        return [n for n, g in Applier._given(view, obj, leaves=True) if gift(g)[0] == "goes"]

    @staticmethod
    def _given(view, obj, asked=False, leaves=False):
        """Facts about what TouchDesigner put into this component."""
        gifts = {n: (o.get("opaque") or {}).get("factory") for n, o in view.objects.items() if folder(n) == obj["name"] and o["logical_id"] is None}
        # They go together, so what one of them reads of another counts for nothing.
        own = {"%s/%s" % (view.snapshot["root"], n) for n, made in gifts.items() if made == "untouched"}
        for n, made in gifts.items():
            if made:
                users = view.objects[n]["consumers"]
                yield n, {"fresh": False, "untouched": made == "untouched", "used": users is None or bool(set(users) - own), "asked": asked, "leaves": leaves}

    def _emptied(self, view, obj, i, approvals):
        """What goes when a component that exists already is to hold nothing of TouchDesigner."""
        out = set()
        for n, g in self._given(view, obj, asked=True):
            what, asks = gift(g)
            if what != "goes":
                raise Denied("E731", "%s was made by TouchDesigner, but it was changed or something uses it" % n)
            token = "delete:%s/%s" % (i, n.rpartition("/")[2])
            if asks and token not in approvals:
                raise Denied("E731", "the plan needs the approval `%s`" % token)
            out.add(n)
        return out

    @staticmethod
    def _no_cycles(inputs):
        state = {}
        for start in inputs:
            stack = [(start, iter([w["src"] for w in inputs[start] if w]))] if start not in state else []
            state.setdefault(start, 1)
            while stack:
                n, it = stack[-1]
                m = next(it, None)
                if m is None:
                    state[n] = 2
                    stack.pop()
                elif state.get(m) == 1:
                    raise Denied("E410", "the wires would form a loop through %s" % m)
                elif m not in state:
                    state[m] = 1
                    stack.append((m, iter([w["src"] for w in inputs.get(m, []) if w])))

    # ---- the only place that changes the project

    def _write(self, w, plan, session, rid, receipt):
        host, scope, view = self.host, w["scope"], w["view"]
        handles = {i: o["handle"] for i, o in view.owned.items()}
        names, results, made, open_ = dict(w["now"]), [], [], []

        def done(index, i, **evidence):
            r = dict({"index": index, "ok": True, "id": i}, **evidence)
            results.append(r)
            self.journal.step(session, rid, index, "done", r)

        index = 0
        try:
            if host.root(scope) is None:
                host.create_root(scope)
            self._unlock(w, names, handles, open_)
            # All new operators exist before the first wire or reference to them.
            creates = [(k, o, x) for k, (o, x) in enumerate(w["work"]) if o["kind"] == "CreateNode"]
            for k, o, x in creates:
                index = k
                file = x["params"].get(TOX)
                handles[o["id"]] = host.create(scope, o["expected_type"], o["name"], o["id"], o["position"], INITIAL in x["params"], file and file["value"])
                names[o["id"]] = o["name"]
                made.append((o["name"], handles[o["id"]]))
                self.journal.step(session, rid, k, "created", {"handle": handles[o["id"]], "name": o["name"]})
            for index, (o, x) in enumerate(w["work"]):
                i = o["id"]
                if o["kind"] == "SetParam" and o["field"] == TOX and i in w["replaced"]:
                    values = {k: self._physical(v, names, names[i]) for k, v in self._values(plan["result"][i]).items()}
                    handles[i] = host.replace(scope, names[i], handles[i], x["driver"]["value"], values, set(plan["approvals"]), w["mine"])
                    done(index, i, field=TOX, handle=handles[i], readback=x["driver"])
            # The plan names one slot at a time. A merge cannot hold the gaps in between, so its last state is written at once.
            rows = {o["id"]: x["inputs"] for o, x in w["work"] if o["kind"] == "SetInput"}
            wired = set()
            # Parameters first: they decide the order of the connectors of components.
            for k, o, x in creates:
                index = k
                for p, d in x["params"].items():
                    if p in (INITIAL, TOX) or p.startswith(FLAG):
                        continue
                    host.set_param(scope, names[o["id"]], handles[o["id"]], p, d)
            # Wires at a component come last, when all its connectors are there and in order.
            later = {i for i, fields in plan["result"].items() if self._at_component(i, fields)}
            # Switches come last of all: a locked or stopped operator would not take the rest.
            switches = [(k, o["id"], p[len(FLAG):], d["value"]) for k, o, x in creates for p, d in x["params"].items() if p.startswith(FLAG)]
            for index, (o, x) in enumerate(w["work"]):
                i, kind = o["id"], o["kind"]
                n, h = names[i], handles[i]
                if kind == "CreateNode":
                    if o["content"] is not None:
                        host.set_text(scope, n, h, o["content"])
                    if i not in later:
                        host.set_inputs(scope, n, h, x["inputs"])
                    done(index, i, name=n, handle=h)
                elif kind == "SetParam" and o["field"].startswith(FLAG):
                    switches.append((index, i, o["field"][len(FLAG):], x["driver"]["value"]))
                elif kind == "SetParam" and o["field"] == TOX and i in w["replaced"]:
                    pass
                elif kind == "SetParam":
                    done(index, i, field=o["field"], readback=host.set_param(scope, n, h, o["field"], x["driver"]))
                elif kind == "SetInput":
                    if i not in wired and i not in later:
                        host.set_inputs(scope, n, h, rows[i])
                        wired.add(i)
                    done(index, i, slot=o["slot"])
                elif kind == "SetContent":
                    host.set_text(scope, n, h, o["after"])
                    done(index, i)
                elif kind == "RenameNode":
                    host.rename(scope, n, h, o["after"])
                    names[i] = o["after"]
                    done(index, i, name=o["after"])
                else:
                    host.delete(scope, n, h)
                    names.pop(i)
                    done(index, i)
            for i in sorted(later):
                fields = plan["result"][i]
                slots = sorted((int(k[3:]), v) for k, v in fields.items() if k.startswith("in."))
                host.set_inputs(scope, names[i], handles[i], [self._wire(v, names) for _, v in slots])
            if w["renamed"] or w["replaced"]:
                self._follow(w, plan, names, handles)
            deep = lambda x: (x[2] == "lock", -names[x[1]].count("/") if x[2] == "lock" else 0, x[0])  # noqa: E731
            for index, i, flag, value in sorted(switches, key=deep):
                host.switch(scope, names[i], handles[i], flag, value)
                if w["work"][index][0]["kind"] == "SetParam":
                    done(index, i, field=FLAG + flag, readback={"mode": "constant", "value": value})
            for i, fields in plan["result"].items():
                if names[i] != ROOT:
                    host.manage(scope, names[i], handles[i], {k[4 + len(FLAG):] for k in fields if k.startswith("par." + FLAG)})
            results.sort(key=lambda r: r["index"])
        except Exception as e:  # noqa: BLE001 - reported as a partial result, never as success or as no effect
            results.append({"index": index, "ok": False, "error": "%s: %s" % (type(e).__name__, str(e)[:500])})
            shut = self._relock(scope, open_, names, handles)
            if shut:
                results[-1]["error"] += "; and not locked again: %s" % "; ".join(shut)
            return self._partial(scope, results, made, receipt)
        try:
            after = snapshot.build(host, scope, self.settings.limits)
        except Exception as e:  # noqa: BLE001
            return receipt("partial", results, message="the network could not be read back: %s" % e)
        for sha in w["files"]:
            host.release(sha)
        wrong = self._verify(scope, plan, after, names, handles)
        more = {"revision": after.revision}
        moved = self._side_effects(view, after, plan, w["emptied"])
        if moved:
            more["side_effects"] = moved
        if wrong:
            return receipt("partial", results, message="the read-back differs from the plan", mismatches=wrong[:50], **more)
        return receipt("applied", results, **more)

    def _unlock(self, w, names, handles, open_):
        """Opens the operators whose lock the plan names as a step, the outer ones first. Notes each before it is touched."""
        steps = [o["id"] for o, _ in w["work"] if o["kind"] == "SetParam" and o["field"] == FLAG + "lock" and o["before"] is True]
        for i in sorted(steps, key=lambda i: names[i].count("/")):
            open_.append(i)
            self.host.switch(w["scope"], names[i], handles[i], "lock", False)

    def _relock(self, scope, open_, names, handles):
        """After a failure: locks them again, the inner ones first. Returns what did not work."""
        bad = []
        for i in sorted((i for i in open_ if i in names), key=lambda i: -names[i].count("/")):
            try:
                self.host.switch(scope, names[i], handles[i], "lock", True)
            except Exception as e:  # noqa: BLE001 - the others still have to be locked
                bad.append("%s: %s" % (names[i], str(e)[:100]))
        return bad

    @staticmethod
    def _at_component(i, fields):
        """Whether a wire of the operator starts or ends at a component of the program."""
        sources = [v.get("src") for k, v in fields.items() if k.startswith("in.") and isinstance(v, dict)]
        return any(k.startswith("in.") for k in fields) and (i.endswith(INSIDE) or any(isinstance(s, str) and s.endswith(INSIDE) for s in sources))

    def _follow(self, w, plan, names, handles):
        """References to a renamed operator must show the new name, whether or not TouchDesigner updated them."""
        view = snapshot.build(self.host, w["scope"], self.settings.limits)
        for i, fields in plan["result"].items():
            obj = view.owned.get(i)
            for key, want in fields.items() if obj else ():
                # Switches have their turn after this.
                if key.startswith("par.") and not key[4:].startswith(FLAG) and not self._holds(w["scope"], obj, key, want, names):
                    self.host.set_param(w["scope"], names[i], handles[i], key[4:], self._physical(want, names, names[i]))

    def _partial(self, scope, results, made, receipt):
        more = {}
        try:
            more["revision"] = snapshot.build(self.host, scope, self.settings.limits).revision
        except Exception as e:  # noqa: BLE001
            more["unreadable"] = str(e)[:200]
        return receipt("partial", results, created=[{"name": n, "handle": h} for n, h in made], message=results[-1]["error"], **more)

    def _verify(self, scope, plan, after, names, handles):
        out = []
        for i, fields in plan["result"].items():
            o = after.owned.get(i)
            if o is None or o["handle"] != handles.get(i):
                out.append("%s is missing or another object" % i)
                continue
            for key, want in fields.items():
                try:
                    good = self._holds(scope, o, key, want, names)
                except (Denied, ValueError, KeyError, TypeError):
                    good = False
                if not good:
                    out.append("%s.%s" % (i, key))
        out.extend("%s still exists" % i for i in plan["removed"] if i in after.owned)
        return out

    @staticmethod
    def _side_effects(before, after, plan, emptied=()):
        """What else changed in the root while the plan ran, for example companions that TouchDesigner docks."""
        touched = {o["id"] for o in plan["operations"]} | set(plan["result"])
        plain = lambda o: {k: o[k] for k in ("handle", "class", "params", "content", "flags") if k in o}  # noqa: E731
        old = {n: o for n, o in before.objects.items() if o["logical_id"] not in touched and n not in emptied}
        new = {n: o for n, o in after.objects.items() if o["logical_id"] not in touched}
        v = {
            "appeared": sorted(set(new) - set(old)),
            "disappeared": sorted(set(old) - set(new)),
            "changed": sorted(n for n in set(old) & set(new) if not canon.same(plain(old[n]), plain(new[n]))),
        }
        return {k: x for k, x in v.items() if x}
