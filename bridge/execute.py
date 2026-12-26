"""The only place that changes the project for a plan: writes a `PreparedPlan`, reads it back and says exactly what happened."""
from . import form, snapshot
from .form import Denied
from .rules import FLAG, INITIAL, INSIDE, ROOT, TOX, UNDER


class Execution:
    """One write of the `PreparedPlan` `plan`. `receipt` makes the answer for the client, `note` puts a step into the journal."""

    def __init__(self, host, limits, plan, receipt, note):
        self.host, self.limits, self.plan, self.receipt, self.note = host, limits, plan, receipt, note
        self.scope = plan.scope
        # Names and handles by logical id, as they are at this moment.
        self.names, self.handles = dict(plan.names), dict(plan.handles)
        self.results, self.made, self.unlocked = [], [], []
        # What components stood under before `_lift` took the wire away, until `_change` leads the new one: drivers by logical id.
        self.lifted = {}
        # The operation that a failure belongs to. The loops below move it.
        self.index = 0

    def run(self):
        try:
            self._write()
        except Exception as e:  # noqa: BLE001 - reported as a partial result, never as success or as no effect
            self.results.append({"index": self.index, "ok": False, "error": "%s: %s" % (type(e).__name__, str(e)[:500])})
            # A locked operator would not take the wire.
            for what, bad in (("not under its component again", self._rehang()), ("not locked again", self._relock())):
                if bad:
                    self.results[-1]["error"] += "; and %s: %s" % (what, "; ".join(bad))
            return self._partial()
        try:
            after = snapshot.build(self.host, self.scope, self.limits)
        except Exception as e:  # noqa: BLE001
            return self.receipt("partial", self.results, message="the network could not be read back: %s" % e)
        for sha in self.plan.files:
            self.host.release(sha)
        wrong = self._verify(after)
        more = {"revision": after.revision}
        moved = side_effects(self.plan, after)
        if moved:
            more["side_effects"] = moved
        if wrong:
            return self.receipt("partial", self.results, message="the read-back differs from the plan", mismatches=wrong[:50], **more)
        return self.receipt("applied", self.results, **more)

    def _write(self):
        if self.host.root(self.scope) is None:
            self.host.create_root(self.scope)
        self._adopt()
        self._unlock()
        # All new operators exist before the first wire or reference to them.
        self._create()
        self._replace()
        # Parameters first: they decide the order of the connectors of components.
        self._fill()
        # Wires at a component come last, when all its connectors are there and in order.
        later = {i for i, fields in self.plan.result.items() if at_component(i, fields)}
        self._lift()
        self._change(later)
        for i in sorted(later):
            slots = sorted((int(k[3:]), v) for k, v in self.plan.result[i].items() if k.startswith("in."))
            self.host.set_inputs(self.scope, self.names[i], self.handles[i], [form.wire(v, self.names) for _, v in slots])
        if self.plan.replaced or any(s.op["kind"] == "RenameNode" for s in self.plan.steps):
            self._follow()
        # Switches come last of all: a locked or stopped operator would not take the rest.
        self._switch()
        self._exports()
        for i, fields in self.plan.result.items():
            if self.names[i] != ROOT:
                self.host.manage(self.scope, self.names[i], self.handles[i], {k[4 + len(FLAG):] for k in fields if k.startswith("par." + FLAG)})
        self.results.sort(key=lambda r: r["index"])

    def _done(self, i, **evidence):
        r = dict({"index": self.index, "ok": True, "id": i}, **evidence)
        self.results.append(r)
        self.note(self.index, "done", r)

    # ---- steps, in this order

    def _unlock(self):
        """Opens the operators whose lock the plan names as a step, the outer ones first. Notes each before it is touched."""
        ops = [s.op for s in self.plan.steps]
        locked = [o["id"] for o in ops if o["kind"] == "SetParam" and o["field"] == FLAG + "lock" and o["before"] is True]
        for i in sorted(locked, key=lambda i: self.names[i].count("/")):
            self.unlocked.append(i)
            self.host.switch(self.scope, self.names[i], self.handles[i], "lock", False)

    def _adopt(self):
        """Marks what the plan takes over, the outer ones first, so that everything after this finds operators of the program."""
        for index, step in enumerate(self.plan.steps):
            if step.op["kind"] == "AdoptNode":
                self.index, i = index, step.op["id"]
                self.handles[i] = self.host.take_over(self.scope, self.names[i], self.handles[i], i)
                self._done(i, name=self.names[i], handle=self.handles[i])

    def _create(self):
        for index, step in self._new():
            self.index, o = index, step.op
            i, name, file = o["id"], o["name"], step.params.get(TOX)
            h = self.host.create(self.scope, o["expected_type"], name, i, o["position"], INITIAL in step.params, file and file["value"])
            self.names[i], self.handles[i] = name, h
            self.made.append((name, h))
            self.note(index, "created", {"handle": h, "name": name})

    def _new(self):
        return [(k, s) for k, s in enumerate(self.plan.steps) if s.op["kind"] == "CreateNode"]

    def _replace(self):
        """Puts new versions of files in place."""
        mine = frozenset(self.plan.names.values())
        for index, step in enumerate(self.plan.steps):
            self.index, i = index, step.op["id"]
            if not self._replaces(step.op):
                continue
            values = {k: form.physical(v, self.names, self.names[i]) for k, v in form.values(self.plan.result[i]).items()}
            self.handles[i] = self.host.replace(self.scope, self.names[i], self.handles[i], step.driver["value"], values, self.plan.approvals, mine)
            self._done(i, field=TOX, handle=self.handles[i], readback=step.driver)

    def _replaces(self, o):
        return o["kind"] == "SetParam" and o["field"] == TOX and o["id"] in self.plan.replaced

    def _fill(self):
        """Parameters of the new operators."""
        for index, step in self._new():
            self.index, i = index, step.op["id"]
            for p, d in step.params.items():
                if p not in (INITIAL, TOX) and not p.startswith(FLAG) and d["mode"] != "export":
                    self.host.set_param(self.scope, self.names[i], self.handles[i], p, d)

    def _lift(self):
        """Two components can change places, so first nothing that moves stands under another one."""
        for index, step in enumerate(self.plan.steps):
            self.index, o, i = index, step.op, step.op["id"]
            if o["kind"] == "SetParam" and o["field"] == UNDER:
                self.lifted[i] = form.physical(form.join(o.get("before_mode", o["mode"]), o["before"]), self.names, self.names[i])
                self.host.set_param(self.scope, self.names[i], self.handles[i], UNDER, {"mode": "default"})

    def _change(self, later):
        """Texts, parameters, wires, names and removals, in the order of the plan. Wires of the operators in `later` are left out."""
        # The plan names one slot at a time. A merge cannot hold the gaps in between, so its last state is written at once.
        rows = {s.op["id"]: s.inputs for s in self.plan.steps if s.op["kind"] == "SetInput" and s.op["id"] not in later}
        for index, step in enumerate(self.plan.steps):
            self.index, o = index, step.op
            i, kind = o["id"], o["kind"]
            at = self.scope, self.names[i], self.handles[i]
            if kind == "CreateNode":
                if o["content"] is not None:
                    self.host.set_text(*at, o["content"])
                if i not in later:
                    self.host.set_inputs(*at, step.inputs)
                self._done(i, name=self.names[i], handle=self.handles[i])
            elif kind == "SetParam":
                # `_switch`, `_exports` and `_replace` do the others.
                if o["field"].startswith(FLAG) or o["mode"] == "export" or self._replaces(o):
                    continue
                self._done(i, field=o["field"], readback=self.host.set_param(*at, o["field"], step.driver))
                if o["field"] == UNDER:
                    self.lifted.pop(i)
            elif kind == "SetInput":
                if i in rows:
                    self.host.set_inputs(*at, rows.pop(i))
                self._done(i, slot=o["slot"])
            elif kind == "SetContent":
                self.host.set_text(*at, o["after"])
                self._done(i)
            elif kind == "AdoptNode":
                continue
            elif kind == "RenameNode":
                self.host.rename(*at, o["after"])
                self.names[i] = o["after"]
                self._done(i, name=o["after"])
            else:
                self.host.delete(*at)
                self.names.pop(i)
                self._done(i)

    def _follow(self):
        """References to a renamed operator must show the new name, whether or not TouchDesigner updated them."""
        view = snapshot.build(self.host, self.scope, self.limits)
        for i, fields in self.plan.result.items():
            obj = view.owned.get(i)
            for key, want in fields.items() if obj else ():
                # Switches have their turn after this.
                if key.startswith("par.") and not key[4:].startswith(FLAG) and want.get("mode") != "export" and not form.holds(self.scope, obj, key, want, self.names):
                    self.host.set_param(self.scope, self.names[i], self.handles[i], key[4:], form.physical(want, self.names, self.names[i]))

    def _switch(self):
        """All switches: locks last, and of those the inner ones first."""
        rows = []
        for index, step in enumerate(self.plan.steps):
            drivers = {step.op["field"]: step.driver} if step.op["kind"] == "SetParam" else step.params
            rows.extend((index, step.op["id"], p[len(FLAG):], d["value"]) for p, d in drivers.items() if p.startswith(FLAG))
        deep = lambda x: (x[2] == "lock", -self.names[x[1]].count("/") if x[2] == "lock" else 0, x[0])  # noqa: E731
        for index, i, flag, value in sorted(rows, key=deep):
            self.index = index
            self.host.switch(self.scope, self.names[i], self.handles[i], flag, value)
            if self.plan.steps[index].op["kind"] == "SetParam":
                self._done(i, field=FLAG + flag, readback={"mode": "constant", "value": value})

    def _exports(self):
        """Parameters that follow a channel, once the operator that exports it has its name and its switch."""
        for index, step in enumerate(self.plan.steps):
            o, self.index = step.op, index
            drivers = {o["field"]: step.driver} if o["kind"] == "SetParam" else step.params
            for p, d in drivers.items():
                if d["mode"] == "export":
                    got = self.host.set_param(self.scope, self.names[o["id"]], self.handles[o["id"]], p, d)
                    if o["kind"] == "SetParam":
                        self._done(o["id"], field=p, readback=got)

    # ---- after the steps

    def _rehang(self):
        """After a failure: leads the wires that were only taken away so far to where they came from. Returns what did not work."""
        bad = []
        for i, before in self.lifted.items():
            try:
                self.host.set_param(self.scope, self.names[i], self.handles[i], UNDER, before)
            except Exception as e:  # noqa: BLE001 - the others still have to be tried
                bad.append("%s: %s" % (self.names[i], str(e)[:100]))
        return bad

    def _relock(self):
        """After a failure: locks them again, the inner ones first. Returns what did not work."""
        bad = []
        for i in sorted((i for i in self.unlocked if i in self.names), key=lambda i: -self.names[i].count("/")):
            try:
                self.host.switch(self.scope, self.names[i], self.handles[i], "lock", True)
            except Exception as e:  # noqa: BLE001 - the others still have to be locked
                bad.append("%s: %s" % (self.names[i], str(e)[:100]))
        return bad

    def _partial(self):
        more = {}
        try:
            more["revision"] = snapshot.build(self.host, self.scope, self.limits).revision
        except Exception as e:  # noqa: BLE001
            more["unreadable"] = str(e)[:200]
        made = [{"name": n, "handle": h} for n, h in self.made]
        return self.receipt("partial", self.results, created=made, message=self.results[-1]["error"], **more)

    def _verify(self, after):
        """What differs from the promised result."""
        out = []
        for i, fields in self.plan.result.items():
            o = after.owned.get(i)
            if o is None or o["handle"] != self.handles.get(i):
                out.append("%s is missing or another object" % i)
                continue
            for key, want in fields.items():
                try:
                    good = form.holds(self.scope, o, key, want, self.names)
                except (Denied, ValueError, KeyError, TypeError):
                    good = False
                if not good:
                    out.append("%s.%s" % (i, key))
        out.extend("%s still exists" % i for i in self.plan.removed if i in after.owned)
        return out


def at_component(i, fields):
    """Whether a wire of the operator starts or ends at a component of the program."""
    sources = [v.get("src") for k, v in fields.items() if k.startswith("in.") and isinstance(v, dict)]
    return any(k.startswith("in.") for k in fields) and (i.endswith(INSIDE) or any(isinstance(s, str) and s.endswith(INSIDE) for s in sources))


def side_effects(plan, after):
    """What else changed in the root while the plan ran, for example companions that TouchDesigner docks."""
    old, new = plan.bystanders, form.bystanders(after.objects, {s.op["id"] for s in plan.steps} | set(plan.result))
    v = {
        "appeared": sorted(set(new) - set(old)),
        "disappeared": sorted(set(old) - set(new)),
        "changed": sorted(n for n in set(old) & set(new) if old[n] != new[n]),
    }
    return {k: x for k, x in v.items() if x}
