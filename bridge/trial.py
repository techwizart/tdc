"""Other values of controls for a moment, so that somebody can look at them. The bridge owns such a trial: it knows the earlier values and gives them
back when the client says so, before anything else reads or writes that network, before a save, when it stops, and at the latest after a deadline.
Everything happens on the main thread."""
import collections
import math
import re
import time

from .rules import TEXT, HostError, controls, described, limits, reads, same_float, style

# Longest time for which a trial may live, and most controls in one.
LEASE_MS, MOST = 120000, 32
# Kinds of controls that only hold a value. The others press, run code, or name a file or an operator, which can do something by itself.
PLAIN = ("toggle", "choice", "combo", "text")


def read(k, name, text):
    """The value that a text means for a control, or HostError."""
    kind = k["kind"]
    if kind in ("float", "int") or isinstance(k.get("default"), list):
        whole = kind == "int"
        if not re.fullmatch(r"[+-]?\d{1,15}" if whole else r"[+-]?(\d{1,300}\.?\d{0,300}|\.\d{1,300})([eE][+-]?\d{1,3})?", text, re.ASCII):
            raise HostError("%s takes a %snumber, not %r" % (name, "whole " if whole else "", text[:80]))
        v, (low, high, above, below) = int(text) if whole else float(text), limits(k)
        if not math.isfinite(v) or above and v < low or below and v > high:
            raise HostError("%s takes numbers %s, not %s" % (name, "from %s to %s" % (low, high) if above and below else "from %s" % low if above else "up to %s" % high, text[:80]))
        return v
    if kind not in PLAIN:
        raise HostError("%s cannot get another value for a moment: a control of the kind `%s` can do something by itself" % (name, kind))
    if kind == "toggle":
        if text not in ("true", "false"):
            raise HostError("%s takes true or false, not %r" % (name, text[:80]))
        return text == "true"
    if kind == "choice" and text not in k["choices"]:
        raise HostError("%s has no choice %r; there are %s" % (name, text[:80], ", ".join(k["choices"])))
    if len(text) > TEXT:
        raise HostError("%s takes at most %d letters" % (name, TEXT))
    return text


class Value:
    """One control with its earlier and its temporary value. Keeps the operator itself, because somebody may rename it meanwhile."""

    def __init__(self, o, name, param, value):
        self.o, self.name, self.param, self.value = o, name, param, value
        self.touched, self.before, self.held = False, None, None

    def row(self, **more):
        return dict({"name": self.name, "param": self.param, "before": self.before, "value": self.value}, **more)

    def set(self):
        p = self.o.par[self.param]
        self.before, self.touched = p.val, True
        try:
            p.val = self.value
        finally:
            # TouchDesigner may store less digits, and only what it holds now can be recognized later.
            self.held = p.val
        if self.held != self.value and not same_float(self.value, self.held):
            raise HostError("%s.%s reads back as %r instead of %r" % (self.name, self.param, self.held, self.value))

    def restore(self, constant):
        """What became of the control: the name of a list in the report, and its row there."""
        try:
            if not self.o.valid:
                return "not_restored", self.row(why="the operator is gone")
            p = self.o.par[self.param]
            if p is None:
                return "not_restored", self.row(why="the control is gone")
            if p.mode != constant or p.val != self.held:
                return "changed_by_hand", self.row(now=p.val if p.mode == constant else p.mode.name.lower())
            p.val = self.before
            if p.val != self.before:
                return "not_restored", self.row(why="it reads back as %r" % (p.val,))
            return "restored", self.row()
        except Exception as e:  # noqa: BLE001 - the other controls still have to be restored
            return "not_restored", self.row(why="%s: %s" % (type(e).__name__, str(e)[:300]))


class Trial:
    def __init__(self, key, root, values, end):
        self.key, self.root, self.values, self.end = key, root, values, end


def _meet(a, b):
    """Whether one of two networks is the other one or stands in it."""
    a, b = a.rstrip("/") + "/", b.rstrip("/") + "/"
    return a.startswith(b) or b.startswith(a)


class Trials:
    def __init__(self, host, log):
        self.host, self.log = host, log
        # By id: those that go on, and what became of the last ones.
        self.active, self.ended = {}, collections.OrderedDict()

    def start(self, scope, view, key, wanted, lease_ms):
        """Checks everything, then sets it. `wanted` holds (operator, control, text). After an error nothing is left."""
        if key in self.active or key in self.ended:
            raise HostError("the trial %s was started before" % key)
        for t in self.active.values():
            if _meet(t.root, scope.root):
                raise HostError("somebody else tries values in %s right now; that ends in %d seconds at the latest" % (t.root, max(1, math.ceil(t.end - time.monotonic()))))
        if len({w[:2] for w in wanted}) != len(wanted):
            raise HostError("one control is named twice")
        t = Trial(key, scope.root, [self._check(scope, view, *w) for w in wanted], time.monotonic() + lease_ms / 1000)
        self.active[key] = t
        try:
            for v in t.values:
                v.set()
        except Exception as e:  # noqa: BLE001 - which error TouchDesigner raises is not documented
            r = self._finish(t, "error")
            left = "; not set back: %s" % ", ".join("%(name)s.%(param)s, before %(before)r, %(why)s" % x for x in r["not_restored"]) if r["not_restored"] else ""
            raise HostError("%s%s" % (e, left)) from None
        self.log("tries %s in %s" % (", ".join("%s.%s" % (v.name, v.param) for v in t.values), t.root))
        return {"trial": key, "lease_ms": lease_ms, "set": [v.row() for v in t.values]}

    def _check(self, scope, view, name, param, text):
        row = view.objects.get(name)
        if row is None:
            raise HostError("no operator %s in %s" % (name, scope.root))
        if row["logical_id"] is None:
            raise HostError("%s does not belong to this program" % name)
        o, own = self.host.child(scope, name), (self.host.record(self.host.child(scope, name)) or {}).get("controls")
        k = described(controls(own["text"]), param) if own else None
        if k is None:
            known = ": %s" % ", ".join(own["names"]) if own else ""
            raise HostError("%s has no control %s of this program%s" % (name, param, known))
        value, p = read(k, "%s.%s" % (name, param), text), o.par[param]
        if p is None or not p.isCustom or reads(p.style) != reads(style(k)):
            raise HostError("%s.%s is not the control of the program any more" % (name, param))
        if p.mode != self.host.modes().CONSTANT:
            raise HostError("%s.%s is driven by its %s, which would be lost" % (name, param, p.mode.name.lower()))
        return Value(o, name, param, value)

    def _finish(self, t, by):
        del self.active[t.key]
        r = {"trial": t.key, "ended_by": by, "restored": [], "changed_by_hand": [], "not_restored": []}
        for v in reversed(t.values):
            if v.touched:
                where, row = v.restore(self.host.modes().CONSTANT)
                r[where].append(row)
        self.ended[t.key] = r
        while len(self.ended) > 32:
            self.ended.popitem(last=False)
        self.log("trial in %s ended by %s: %s" % (t.root, by, ", ".join("%d %s" % (len(r[k]), k) for k in ("restored", "changed_by_hand", "not_restored"))))
        return r

    def end(self, key):
        """Gives the values back. Asked again it only says what became of them, and an unknown trial never began."""
        t = self.active.get(key)
        return self._finish(t, "client") if t else self.ended.get(key) or {"trial": key, "ended_by": "nothing", "restored": [], "changed_by_hand": [], "not_restored": []}

    def end_at(self, path, by):
        """Ends those in the network with this path, around it or in it."""
        for t in [t for t in self.active.values() if _meet(t.root, path)]:
            self._finish(t, by)

    def end_all(self, by):
        for t in list(self.active.values()):
            self._finish(t, by)

    def expire(self):
        for t in [t for t in self.active.values() if time.monotonic() >= t.end]:
            self._finish(t, "deadline")
