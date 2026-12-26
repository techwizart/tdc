"""Checks one plan against the project as it is now, before the first change: names, files, values, wires, and that nothing is lost without a yes.

Changes nothing outside the throw-away component in the bridge. `prepare` is the way in; the write gets only the `PreparedPlan` that it returns."""
import re

from . import canon, form
from .form import EXTERNAL, Denied, join
from .reading import CELLS
from .rules import CONTROLS, DELAYS, EMPTY, FLAG, INITIAL, INSIDE, LOOKS, MOST, ROOT, SWITCHES, TOX, UNDER, block, controls, described, gift, load_token, style, tox, unchecked
from .settings import folder, valid_path

# Kinds of operations in the order of the protocol.
ORDER = ("AdoptNode", "CreateNode", "SetParam", "SetContent", "SetInput", "RenameNode", "DeleteNode")

# From the strictest to the one without limits.
POLICIES = ("native", "references", "declared", "open")


def number(x):
    return isinstance(x, (int, float)) and not isinstance(x, bool)


def takes(info, x):
    """Whether a parameter of this kind takes the constant. A menu without items says nothing about them, so TouchDesigner decides."""
    return {
        "bool": isinstance(x, bool), "number": number(x), "int": number(x) and float(x).is_integer(), "other": number(x) or isinstance(x, str),
        "menu": isinstance(x, str) and (not info["menu"] or x in info["menu"]), "op": isinstance(x, str), "string": isinstance(x, str),
    }[info["kind"]]  # fmt: skip


def answer(question, *a):
    """What the host says about a class or a file. One that this TouchDesigner cannot make is a reason to refuse."""
    try:
        return question(*a)
    except RuntimeError as e:
        raise Denied("E702", str(e)) from None


def prepare(host, scope, plan, view):
    """The plan, ready to be written, or `Denied`. `view` is the network as it is now."""
    check = Check(host, scope, plan, view)
    check.run()
    touched = {o["id"] for o in check.ops} | set(plan["result"])
    others = {n: o for n, o in view.objects.items() if n not in check.emptied}
    return form.PreparedPlan(
        scope=scope,
        steps=tuple(form.Step(form.fixed(o), **form.fixed(x)) for o, x in check.work),
        result=form.fixed(plan["result"]),
        removed=form.fixed(plan["removed"]),
        names=form.fixed(check.now),
        handles=form.fixed({i: o["handle"] for i, o in view.owned.items()}),
        replaced=frozenset(check.replaced),
        approvals=frozenset(check.approvals),
        files=frozenset(f["sha256"] for f in check.files.values()),
        bystanders=form.bystanders(others, touched),
    )


class Check:
    """The checks of `prepare`, with what they learn on the way."""

    def __init__(self, host, scope, plan, view):
        self.host, self.scope, self.plan, self.view = host, scope, plan, view
        self.ops, self.approvals = plan["operations"], set(plan["approvals"])
        # Names by logical id: now, and after the plan. `_names` fills the second in and refuses names that cannot be.
        self.now, self.final = view.names(), view.names()
        # Operations that make an operator, by id, and the ids of the operators that go.
        self.created, self.gone = {}, set()
        self._names()
        # Names by logical id during the write: what exists, and what the plan makes.
        self.everyone = dict(self.now, **{i: o["name"] for i, o in self.created.items()})
        self.by_name = {v: k for k, v in self.everyone.items()}
        # Every name that something may refer to.
        self.present = set(view.objects) | set(self.everyone.values()) | set(self.final.values())
        # A component of the program gets its connectors from the operators in it, which this plan may still change.
        self.open = {n for n, i in self.by_name.items() if i.endswith(INSIDE)}
        # Wires by name. The operations change them one after another.
        self.inputs = {n: list(o["inputs"]) for n, o in view.objects.items()}
        # The component above each other one, by name, in the same way.
        self.above = {n: o["params"][UNDER]["value"] for n, o in view.objects.items() if UNDER in o["params"]}
        self.mine = {o["name"] for o in view.owned.values()}
        # Files that the plan takes components from, by operator, and which operators get another one.
        self.files, self.replaced = {}, set()
        # First contents that go because a component is to be empty.
        self.emptied = set()
        # Each operation with the other fields of its `Step`.
        self.work = []
        self._shapes = {}

    def run(self):
        self._policy()
        self._unchecked_files()
        self._component_files()
        # Everything about classes is learned before the first change.
        self._learn()
        self._contents_of_new()
        self._fields_of_replaced()
        self.work = [(o, self._operation(o)) for o in self.ops]
        self._enough_inputs()
        self._what_goes()
        self._promises()

    def _approved(self, tokens):
        missing = sorted(set(tokens) - self.approvals)
        if missing:
            raise Denied("E731", "the plan needs the approval `%s`" % missing[0])

    # ---- names

    def _names(self):
        """The names after the plan. Each must be free at its turn."""
        taken = set(self.view.objects) | set(self.view.utilities)
        for o in self.ops:
            if o["kind"] == "CreateNode":
                self._name_new(o, taken)
                continue
            obj = self.view.owned.get(o["id"])
            if obj is None or o["id"] not in self.plan["preconditions"]:
                raise Denied("E712", "%s is not a managed operator, or the plan does not say which one it means" % o["id"])
            if obj["class"] != o["expected_type"]:
                raise Denied("E712", "%s is a %s" % (o["id"], obj["class"]))
            if o["kind"] == "RenameNode":
                self._rename(o, obj, taken)
            elif o["kind"] == "DeleteNode":
                if o["id"] in self.gone:
                    raise Denied("E701", "the plan deletes %s twice" % o["id"])
                self.gone.add(o["id"])
        for o in self.ops:
            # The component around an operator that is taken over is one of the program as well.
            if o["kind"] == "AdoptNode" and folder(o["name"]) != self._home(o["id"]):
                raise Denied("E731", "%s cannot become %s: another component holds it" % (o["name"], o["id"]))
        order = [ORDER.index(o["kind"]) for o in self.ops]
        if order != sorted(order):
            raise Denied("E701", "the operations are not in the order of the protocol")

    def _name_new(self, o, taken):
        i, name = o["id"], o["name"]
        if folder(name) != self._home(i):
            raise Denied("E731", "%s cannot be created: its component does not exist" % name)
        root = i.count("/") == 1 and i.endswith(INSIDE)
        usable = root == (name == ROOT) and (root or valid_path(name)) and i and not i.startswith(EXTERNAL)
        if not usable or name in taken or i in self.now or i in self.created:
            raise Denied("E731", "%s cannot be created: the name or the id is taken or not usable" % name)
        if len(o["position"]) != 2 or not all(type(x) is int and abs(x) < 10**6 for x in o["position"]):
            raise Denied("E701", "%s has no usable position" % name)
        taken.add(name)
        self.created[i], self.final[i] = o, name

    def _home(self, i):
        """Name of the component that holds the operator with this id. It comes earlier in the plan or exists; None if it does not."""
        home = i.rpartition("/@/")
        return self.final.get(home[0] + "/@") if home[1] else ""

    def _rename(self, o, obj, taken):
        i, before, after = o["id"], o["before"], o["after"]
        if before != self.final[i] or not valid_path(after) or after in taken or folder(after) != folder(before):
            raise Denied("E731", "%s cannot be renamed to %s" % (before, after))
        if any(n.startswith(obj["name"] + "/") for n in self.view.objects):
            raise Denied("E731", "%s is a component with operators; rename it in TouchDesigner" % obj["name"])
        users = None if self.view.references is None else sorted(self.view.references[obj["name"]])
        if users is None or users:
            raise Denied("E731", "renaming %s could break %s" % (obj["name"], "unknown users" if users is None else ", ".join(users[:5])))
        taken.discard(before)
        taken.add(after)
        self.final[i] = after

    # ---- policy

    def _policy(self):
        """What the policy that the plan states does not allow, whoever made the plan. The same as `check_policy` of the client."""
        level = self.plan["policy"]
        if level not in POLICIES:
            raise Denied("E610", "there is no policy `%s`" % level[:40])
        for o in self.ops:
            made = o["kind"] == "CreateNode"
            rows = o["params"] if made else {o["field"]: {"mode": o["mode"]}} if o["kind"] == "SetParam" else {}
            modes = {v.get("mode") for v in rows.values() if isinstance(v, dict)}
            if level != "open" and "opaque" in modes:
                raise Denied("E610", "policy `%s` does not allow a value in %s that nobody can interpret" % (level, o["id"]))
            if level != "open" and self._python(o):
                raise Denied("E610", "policy `%s` does not allow the code that a Python parameter of %s would get" % (level, o["id"]))
            text = TOX in rows or o["kind"] == "SetContent" or made and o["content"] is not None
            if modes & {"expression", "bind"} and level == "native" or text and level not in ("declared", "open"):
                raise Denied("E610", "policy `%s` does not allow new code in %s" % (level, o["id"]))

    def _python(self, o):
        """Whether an operation puts code into a Python parameter that the program gave a component, as a value or as a start value."""
        rows = o["params"] if o["kind"] == "CreateNode" else {o["field"]: join(o["mode"], o["after"])} if o["kind"] == "SetParam" else {}
        text = (self.plan["result"].get(o["id"], {}).get("par." + CONTROLS) or {}).get("value")
        try:
            listed = controls(text) if text and any(k == CONTROLS or k[:1].isupper() for k in rows) else []
        except ValueError as e:
            raise Denied("E701", "%s: %s" % (o["id"], e)) from None
        code = lambda k: k is not None and k["kind"] == "python"  # noqa: E731
        if CONTROLS in rows and any(code(k) and k["default"] for r in listed for k in [r, *r.get("rows", ())]):
            return True
        return any(v.get("mode") != "default" and v.get("value") != "" and code(described(listed, k)) for k, v in rows.items() if k[:1].isupper())

    # ---- files

    def _unchecked_files(self):
        """Files of the computer with TouchDesigner that a parameter makes it load. Nobody checked them, so each needs a yes."""
        bases = {i: tox(o["params"][TOX]["value"])["base"] for i, o in self.view.owned.items() if TOX in o["params"]}
        for o in self.ops:
            if o["kind"] not in ("CreateNode", "SetParam"):
                continue
            rows = o["params"] if o["kind"] == "CreateNode" else {o["field"]: join(o["mode"], o["after"])}
            for k, v in rows.items():
                token = unchecked(bases.get(o["id"], o["expected_type"]), o["id"], k, v if isinstance(v, dict) else {})
                if token and self.plan["policy"] != "open":
                    raise Denied("E610", "policy `%s` does not allow %s to load a file that nobody checked" % (self.plan["policy"], o["id"]))
                if token:
                    self._approved([token])

    def _component_files(self):
        """Files that hold a component. Nothing is loaded without a yes to exactly this file, unless one from the same file stands in the project
        already."""
        known = {tox(o["params"][TOX]["value"])["sha256"] for o in self.view.owned.values() if o["params"].get(TOX)}
        for o in self.ops:
            made, i = o["kind"] == "CreateNode", o["id"]
            v = o["params"].get(TOX) if made else join(o["mode"], o["after"]) if o["kind"] == "SetParam" and o["field"] == TOX else None
            if v is None:
                continue
            try:
                if not isinstance(v, dict) or v.get("mode") != "constant" or i.endswith(INSIDE):
                    raise ValueError("it is no plain value")
                self.files[i] = f = tox(v.get("value"))
                old = None if made else tox(self.view.owned[i]["params"][TOX]["value"])
            except (ValueError, KeyError) as e:
                raise Denied("E701", "%s: %s" % (i, e)) from None
            if f["sha256"] not in known:
                self._approved([load_token(f["path"], f["sha256"])])
            if old is not None and old["sha256"] != f["sha256"]:
                self.replaced.add(i)
            if (made or i in self.replaced) and f["sha256"] not in self.host.files:
                raise Denied("E702", "the bridge does not have %s any more; send again" % f["path"])

    # ---- classes

    def _learn(self):
        for i, o in self.created.items():
            self._shapes[i] = answer(self._shape_of_file, self.files[i]) if i in self.files else answer(self.host.probe, o["expected_type"])
        for i in sorted(self.replaced):
            problem, needs = answer(
                self.host.upgrade_needs, self.scope, self.now[i], i, self.files[i]["sha256"], form.values(self.plan["result"].get(i)), self.view.controls, self.mine
            )
            if problem:
                raise Denied("E731", problem)
            self._approved(needs)
            self._shapes[i] = self._shape_of_file(self.files[i])

    def _shape_of_file(self, file):
        x = self.host.probe_tox(file["sha256"])
        if x["about"]["class"] != file["base"]:
            raise RuntimeError("%s holds a %s, not a %s; learn it again" % (file["path"], x["about"]["class"], file["base"]))
        return x["shape"]

    def _shape(self, i):
        if i not in self._shapes:
            self._shapes[i] = self.host.shape(self.scope, self.now[i])
        return self._shapes[i]

    def _contents_of_new(self):
        """A new component may bring operators of its own, whose names are taken then."""
        homes = {o["name"]: i for i, o in self.created.items() if i.endswith(INSIDE) and INITIAL not in o["params"]}
        for o in self.created.values():
            home = homes.get(folder(o["name"]))
            brings = [x.split(" ")[0] for x in (self._shapes[home]["inside"] or [0])[1:]] if home else []
            if o["name"].rpartition("/")[2] in brings:
                raise Denied("E731", "%s cannot be created: TouchDesigner puts an operator of that name into a new %s; give yours another :id"
                             % (o["name"], self.created[home]["expected_type"]))  # fmt: skip

    # ---- one parameter

    def _param(self, i, field, logical):
        """The driver of one field as the host writes it."""
        if field == CONTROLS and i not in self.files and (i.endswith(INSIDE) or self._shape(i)["family"] == "COMP"):
            self._controls(i, logical)
        elif field == TOX:
            if i not in self.files:
                raise Denied("E701", "%s cannot come from %r" % (self.everyone[i], logical))
        elif field == INITIAL:
            if not i.endswith(INSIDE) or self.everyone[i] == ROOT or logical != {"mode": "constant", "value": EMPTY}:
                raise Denied("E701", "%s cannot be brought to %r" % (self.everyone[i], logical))
        elif field.startswith(FLAG):
            self._switch(i, field, logical)
        elif field == UNDER:
            return self._under(i, logical)
        else:
            return self._driver(i, field, logical)
        return logical

    def _controls(self, i, logical):
        name, text = self.everyone[i], None
        if logical.get("mode") == "constant":
            text = logical.get("value")
            try:
                controls(text)
            except ValueError as e:
                raise Denied("E701", "%s: %s" % (name, e)) from None
        elif logical.get("mode") != "default":
            raise Denied("E702", "the controls of %s are a list or nothing" % name)
        taken = [o["field"] for o in self.plan["operations"] if o["kind"] == "SetParam" and o["id"] == i and o.get("before_mode") == "default" and o["field"][:1].isupper()]
        problem, needs = self.host.control_needs(self.scope, name, i, text, self.view.controls, taken)
        if problem:
            raise Denied("E731", problem)
        self._approved(needs)

    def _switch(self, i, field, logical):
        name, flag, value = self.everyone[i], field[len(FLAG):], logical.get("value")
        if flag in LOOKS and name != ROOT and logical.get("mode") == "constant" and isinstance(value, str):
            if flag == "color" and not re.fullmatch("#[0-9a-f]{6}", value):
                raise Denied("E210", "%s: the color %r is not written like #33aa66" % (name, value))
            return
        if flag not in SWITCHES or name == ROOT or logical.get("mode") != "constant" or not isinstance(value, bool):
            raise Denied("E701", "%s has no such switch: %s" % (name, field))
        if i in self.files:
            kind = self.files[i]["base"]
        else:
            kind = self.created[i]["expected_type"] if i in self.created else self.host.child(self.scope, self.now[i]).OPType
        if flag not in answer(self.host.switches, kind):
            raise Denied("E302", "%s: this TouchDesigner cannot switch the flag %s of a %s" % (name, flag, kind))

    def _under(self, i, logical):
        name, v = self.everyone[i], form.physical(logical, self.everyone, self.everyone[i])
        if name == ROOT or not self._shape(i)["above"]:
            raise Denied("E302", "%s has no connector at the top" % name)
        if v == {"mode": "default"}:
            self.above.pop(name, None)
            return v
        up = v.get("value") if logical.get("mode") == "reference" else None
        if up not in self.present or folder(up) != folder(name) or up == name:
            raise Denied("E731", "%s cannot stand under %r, which is no other component in the same network" % (name, up))
        src = self.by_name.get(up)
        if not (self._shape(src) if src is not None else self.host.shape(self.scope, up))["below"]:
            raise Denied("E731", "%s has no connector at the bottom, so %s cannot stand under it" % (up, name))
        self.above[name] = up
        return v

    def _driver(self, i, field, logical):
        name, shape = self.everyone[i], self._shape(i)
        info = self._control(i, field) or shape["params"].get(field)
        later = None if info else block(shape["sequences"], field)
        if later:
            info = shape["params"].get(later[2])
        if info is None:
            raise Denied("E302", "%s has no parameter %s in this TouchDesigner" % (name, field))
        v = form.physical(logical, self.everyone, name)
        if v["mode"] == "export":
            self._export(name, field, info, logical)
        else:
            form.writable(field, info["style"], v)
        if info["read_only"]:
            raise Denied("E731", "%s.%s is read-only" % (name, field))
        if v["mode"] == "constant":
            self._constant(i, field, info, v.get("value"), logical.get("mode") in ("reference", "references"))
        return v

    def _export(self, name, field, info, logical):
        """TouchDesigner makes the export itself, from the name of a channel. So the plan has to bring an operator that exports in that way."""
        by = self.plan["result"].get(logical.get("source")) or {}
        ready = {"par." + FLAG + "export": True, "par.exportmethod": "autoname"}
        if any((by.get(k) or {}).get("value") != v for k, v in ready.items()):
            raise Denied("E702", "`%s.%s` follows a channel of an operator that exports nothing; write `(export ...)`, or read the channel in an expression" % (name, field))
        if info["style"] in ("Pulse", "Header", "Sequence") or info["kind"] not in ("number", "int", "bool", "menu"):
            raise Denied("E302", "%s.%s takes no channel export" % (name, field))

    def _control(self, i, field):
        """What a custom parameter takes that the program itself gives the component, as in `shapes.param_shape`."""
        text = (self.plan["result"][i].get("par." + CONTROLS) or {}).get("value") if field[:1].isupper() and i not in self.files else None
        k = described(controls(text), field) if text else None
        if k is None:
            return None
        kind = {"int": "int", "toggle": "bool", "choice": "menu", "pick": "op", "python": "other"}.get(k["kind"])
        kind = kind or ("number" if k["kind"] == "float" or isinstance(k.get("default"), list) else "string")
        shown = "Pulse" if k["kind"] in ("pulse", "momentary") else style(k)
        return {"style": shown, "kind": kind, "menu": k.get("choices"), "read_only": False}

    def _constant(self, i, field, info, x, refers):
        if not takes(info, x) or number(x) and i in self.files and not self._in_range(i, field, x):
            raise Denied("E210", "%s.%s does not take the value %r" % (self.everyone[i], field, x))
        for name in x.split() if refers else ():
            if info["kind"] != "op" or name not in self.present and name.split("/")[0] not in self.present:
                raise Denied("E731", "%s.%s cannot refer to %s" % (self.everyone[i], field, name))

    def _in_range(self, i, field, x):
        """Whether a component from a file takes the number. Its parameters have limits that no catalog knows."""
        told = self.host.probe_tox(self.files[i]["sha256"])["about"]["interface"]["params"].get(field) or {}
        low, high = told.get("range") or (None, None)
        return (low is None or x >= low) and (high is None or x <= high)

    # ---- one wire

    def _wire(self, i, slot, v):
        w, name = form.wire(v, self.everyone), self.everyone[i]
        if not 0 <= slot < (MOST if name in self.open else min(self._shape(i)["max_inputs"], MOST)):
            raise Denied("E731", "%s has no input %d" % (name, slot))
        if w is None:
            return None
        if w["src"] not in self.present or folder(w["src"]) != folder(name):
            raise Denied("E731", "input %d of %s names %s, which is not in the same network" % (slot, name, w["src"]))
        src = self.by_name.get(w["src"])
        s = self._shape(src) if src is not None else self.host.shape(self.scope, w["src"])
        if s["family"] != self._shape(i)["family"] and not self._class(name).endswith("COMP") and not self._class(w["src"]).endswith("COMP"):
            raise Denied("E320", "%s cannot feed %s: %s into %s" % (w["src"], name, s["family"], self._shape(i)["family"]))
        if w["src"] not in self.open and w["out"] >= s["outputs"]:
            raise Denied("E731", "%s has no output %d" % (w["src"], w["out"]))
        return w

    def _class(self, name):
        made = self.created.get(self.by_name.get(name))
        return made["expected_type"] if made else self.view.objects[name]["class"]

    # ---- operations

    def _fields_of_replaced(self):
        """A new version gets all values and wires of the program again, also those that this plan does not change."""
        for i in sorted(self.replaced):
            fields = self.plan["result"][i]
            for k, v in fields.items():
                if k.startswith("in."):
                    self._wire(i, int(k[3:]), v)
                elif k in form.values(fields):
                    self._param(i, k[4:], v)

    def _operation(self, o):
        """What the write needs for one operation, as fields of `Step`."""
        kind, obj = o["kind"], self.view.owned.get(o["id"])
        if kind == "CreateNode":
            return self._create(o)
        if kind == "SetParam":
            return self._set_param(o, obj)
        if kind == "SetInput":
            return self._set_input(o, obj)
        if kind == "SetContent":
            self._content(o["id"], o["after"])
        if kind == "SetContent" and obj["content"] is None:
            raise Denied("E702", "the text of %s cannot be read, so it is not replaced" % o["id"])
        if kind == "SetContent" and not canon.same(obj["content"], o["before"]):
            raise Denied("E710", "the text of %s changed after planning" % o["id"])
        if kind == "DeleteNode":
            self._delete(o, obj)
        return {}

    def _create(self, o):
        i = o["id"]
        row = self.inputs[o["name"]] = [self._wire(i, k, v) for k, v in enumerate(o["inputs"])]
        if o["content"] is not None:
            self._content(i, o["content"])
        return {"params": {k: self._param(i, k, v) for k, v in sorted(o["params"].items())}, "inputs": row}

    def _content(self, i, text):
        """Whether the operator takes the text, and whether it can be read back afterwards."""
        how = self._shape(i)["text"]
        if how is None:
            raise Denied("E610", "%s cannot carry text" % self.everyone[i])
        rows = [r.split("\t") for r in text.split("\n")]
        if how == "table" and (len({len(r) for r in rows}) > 1 or "\r" in text or sum(map(len, rows)) > CELLS):
            raise Denied("E702", "%s does not take this table: its rows have to be equally long, with at most %d cells in all" % (self.everyone[i], CELLS))

    def _set_param(self, o, obj):
        i, field = o["id"], o["field"]
        if not form.holds(self.scope, obj, "par." + field, join(o.get("before_mode", o["mode"]), o["before"]), self.now):
            raise Denied("E710", "%s.%s no longer holds the planned previous value" % (i, field))
        if field == INITIAL:
            self.emptied |= self._first_contents(obj, i)
        if field[:1].isupper() and o.get("before_mode") == "default" and i not in self.files:
            # The program takes over a position. A new list of controls asks for that itself.
            listed = any(x["kind"] == "SetParam" and x["id"] == i and x["field"] == CONTROLS for x in self.plan["operations"])
            now = self.plan["result"][i].get("par." + CONTROLS)
            if now and not listed:
                self._controls(i, now)
        return {"driver": self._param(i, field, join(o["mode"], o["after"]))}

    def _set_input(self, o, obj):
        i, slot = o["id"], o["slot"]
        if not form.holds(self.scope, obj, "in.%d" % slot, o["before"], self.now):
            raise Denied("E710", "input %d of %s changed" % (slot, i))
        row, w = self.inputs[obj["name"]], self._wire(i, slot, o["after"])
        row.extend([None] * (slot + 1 - len(row)))
        row[slot] = w
        return {"inputs": list(row)}

    def _delete(self, o, obj):
        i, opaque = o["id"], obj.get("opaque") or {}
        if "delete:" + i not in self.approvals or obj["name"] != o["name"]:
            raise Denied("E731", "deleting %s is not approved" % i)
        if obj["consumers"] != [] or set(opaque) - {"docked"} or len(along(self.view, obj)) != len(opaque.get("docked", [])):
            raise Denied("E731", "%s has users or contents that this host cannot account for" % i)
        notes = self.host.notes_of_people(self.scope, obj["name"]) if i.endswith(INSIDE) and obj["name"] != ROOT else []
        if notes:
            raise Denied("E731", "%s holds a note that a person wrote: %s; move or delete it first" % (obj["name"], ", ".join(notes[:5])))

    def _first_contents(self, obj, i):
        """What goes when a component that exists already is to hold nothing of TouchDesigner."""
        out = set()
        for n, g in given(self.view, obj, asked=True):
            what, asks = gift(g)
            if what != "goes":
                raise Denied("E731", "%s was made by TouchDesigner, but it was changed or something uses it" % n)
            if asks:
                self._approved(["delete:%s/%s" % (i, n.rpartition("/")[2])])
            out.add(n)
        return out

    # ---- the plan as a whole

    def _enough_inputs(self):
        for o in self.ops:
            if o["kind"] in ("CreateNode", "SetInput"):
                name = self.everyone[o["id"]]
                have, need = sum(w is not None for w in self.inputs[name]), self._shape(o["id"])["min_inputs"]
                if have < need:
                    raise Denied("E320", "%s needs at least %d input(s), the plan gives it %d" % (name, need, have))

    def _what_goes(self):
        """Nothing may stay in a component that goes, or read an operator that goes. The wires that stay form no loop."""
        leaves = [self.view.owned[o["id"]] for o in self.ops if o["kind"] == "DeleteNode"]
        self._nothing_inside(leaves)
        # What goes in and out of a component is not connected as a whole. TouchDesigner looks at the operators inside.
        mine = set(self.everyone.values())
        no_cycles({n: [] if n in self.open or self._class(n) in DELAYS else row for n, row in self.inputs.items()}, mine)
        no_cycles({n: [{"src": self.above[n]}] if n in self.above else [] for n in self.present}, mine)
        self._nothing_reads({x["name"] for x in leaves} | self.emptied)

    def _nothing_inside(self, leaves):
        gone = {x["name"] for x in leaves}
        # Only these can hold something that TouchDesigner made, so nothing else needs a search.
        homes = {folder(n) for n, o in self.view.objects.items() if o["logical_id"] is None}
        with_them = {n for x in leaves for n in along(self.view, x) + (untouched(self.view, x) if x["name"] in homes else [])} | self.emptied
        stay = {n for n in self.view.objects if n not in gone and n not in with_them}
        for n in stay | {o["name"] for o in self.created.values()}:
            while folder(n):
                n = folder(n)
                if n in gone:
                    raise Denied("E731", "%s still has contents that the plan does not remove" % n)

    def _nothing_reads(self, gone):
        for n, up in self.above.items():
            if up in gone and n not in gone:
                raise Denied("E731", "%s still stands under %s" % (n, up))
        for n, row in self.inputs.items():
            used = {w["src"] for w in row if w} & gone
            if used and n not in gone:
                raise Denied("E731", "%s still reads %s" % (n, sorted(used)[0]))

    def _promises(self):
        """The promised result names operators that will exist, and switches that stand as it says."""
        moves = {(o["id"], o["field"]) for o in self.ops if o["kind"] == "SetParam"}
        written = {o["id"] for o in self.ops if o["kind"] == "SetContent"}
        for i, fields in self.plan["result"].items():
            if i not in self.final or i in self.gone or not isinstance(fields, dict):
                raise Denied("E701", "the promised result names %s, which will not exist" % i)
            # A switch that the plan leaves alone is not in the revision while no program managed it.
            for k, want in fields.items() if i in self.view.owned else ():
                if k.startswith("par." + FLAG) and (i, k[4:]) not in moves and not form.holds(self.scope, self.view.owned[i], k, want, self.now):
                    raise Denied("E710", "%s.%s changed after planning" % (i, k[4:]))
                # The revision says nothing about contents.
                if k == "content" and i not in written and not canon.same(self.view.owned[i]["content"], want):
                    raise Denied("E710", "the text of %s changed after planning" % i)


def along(view, obj):
    """Operators that TouchDesigner docked at this one and removes together with it."""
    home = folder(obj["name"])
    names = [(home + "/" if home else "") + d for d in (obj.get("opaque") or {}).get("docked", [])]
    return [n for n in names if n in view.objects and view.objects[n]["logical_id"] is None]


def untouched(view, obj):
    """Operators that TouchDesigner put into this component when it was made, and that nobody changed or uses. They go with it."""
    return [n for n, g in given(view, obj, leaves=True) if gift(g)[0] == "goes"]


def given(view, obj, asked=False, leaves=False):
    """Facts about what TouchDesigner put into this component."""
    gifts = {n: (o.get("opaque") or {}).get("factory") for n, o in view.objects.items() if folder(n) == obj["name"] and o["logical_id"] is None}
    # They go together, so what one of them reads of another counts for nothing.
    own = {"%s/%s" % (view.snapshot["root"], n) for n, made in gifts.items() if made == "untouched"}
    for n, made in gifts.items():
        if made:
            users = view.objects[n]["consumers"]
            yield n, {"fresh": False, "untouched": made == "untouched", "used": users is None or bool(set(users) - own), "asked": asked, "leaves": leaves}


def no_cycles(inputs, mine):
    """Refuses a loop through an operator of the program. One only among operators of people is theirs."""
    if not _has_loop(inputs):
        return
    for n in sorted(mine & inputs.keys()):
        seen, stack = set(), [n]
        while stack:
            for m in (w["src"] for w in inputs.get(stack.pop(), []) if w):
                if m == n:
                    raise Denied("E410", "the wires would form a loop through %s" % n)
                if m not in seen:
                    seen.add(m)
                    stack.append(m)


def _has_loop(inputs):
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
                return True
            elif m not in state:
                state[m] = 1
                stack.append((m, iter([w["src"] for w in inputs.get(m, []) if w])))
    return False
