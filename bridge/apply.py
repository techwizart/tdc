"""One request to apply a plan, on the main thread: answer a repeated one from the journal, check everything, write, record the receipt."""
import re

from . import canon, form, snapshot
from .execute import Execution
from .feasible import prepare
from .form import Denied, check_shape
from .form import writable  # noqa: F401 - used from here by the tests
from .settings import Scope, SettingsError, valid_path


class Unresolved(RuntimeError):
    """The request is known but has no final receipt. Its outcome must stay open for the client."""


def _opened(plan):
    names = plan.get("opened", [])
    if not isinstance(names, list) or not all(isinstance(n, str) and valid_path(n) for n in names):
        raise Denied("E701", "the plan names no usable components in `opened`")
    return tuple(names)


def may_adopt(host, scope, view, taken, approvals):
    """Whether everything that a plan takes over is still what it was, belongs to nobody else, and was approved."""
    ids, names = [o["id"] for o in taken], [o["name"] for o in taken]
    if len(set(ids)) != len(ids) or len(set(names)) != len(names):
        raise Denied("E701", "the plan takes an operator over twice")
    for o in taken:
        row, i, name = view.objects.get(o["name"]), o["id"], o["name"]
        if row is None or row["handle"] != o["handle"] or row["class"] != o["expected_type"]:
            raise Denied("E712", "%s is not the operator that was to be taken over" % name)
        if row["logical_id"] not in (None, i) or i in view.owned and view.owned[i]["name"] != name:
            raise Denied("E731", "%s or the identity %s belongs to the program already" % (name, i))
        owner = host.owner_of(host.child(scope, name, o["handle"]), scope)
        if owner:
            raise Denied("E731", "%s cannot be taken over: it belongs to %s" % (name, owner))
        # A yes to a component covers what is in it.
        homes = [i[:k + 2] for k in range(len(i)) if i.startswith("/@/", k)]
        if not any("adopt:" + x in approvals for x in [i, *(h for h in homes if h in ids)]):
            raise Denied("E731", "the plan needs the approval `adopt:%s`" % i)


class Applier:
    def __init__(self, host, settings, journal):
        self.host, self.settings, self.journal = host, settings, journal
        self.busy = False

    def run(self, a):
        """Receipt for one apply request. Raises only when the outcome must be treated as unknown."""
        rid, plan_hash, session, plan = a["request_id"], a["plan_hash"], a["session"], a["plan"]

        def receipt(outcome, results, **more):
            return dict({"request_id": rid, "plan_hash": plan_hash, "outcome": outcome, "results": results}, **more)

        def refuse(e):
            return receipt("refused", [], code=e.code, message=str(e))

        try:
            row = self._known(a)
            if row is not None:
                return self._repeated(row, rid, plan_hash)
        except Denied as e:
            return refuse(e)
        if self.busy:
            r = refuse(Denied("E720", "another plan is being applied"))
            self.journal.finish(session, rid, "refused", r)
            return r
        self.busy = True
        try:
            try:
                ready = self._check(a, plan)
            except Denied as e:
                r = refuse(e)
            except Exception as e:  # noqa: BLE001 - nothing was written yet
                r = refuse(Denied("E701", "the checks failed: %s: %s" % (type(e).__name__, e)))
            else:
                note = lambda index, state, v: self.journal.step(session, rid, index, state, v)  # noqa: E731
                r = Execution(self.host, self.settings.limits, ready, receipt, note).run()
            self.journal.finish(session, rid, r["outcome"], r)
            return r
        finally:
            self.busy = False

    def pulse(self, scope, a):
        """Presses one pulse parameter of an operator of the program, for each request at most once."""
        rid, name, param, session = a["request_id"], a["name"], a["param"], self.host.session
        if not re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", rid):
            raise Denied("E701", "malformed request id")
        digest = canon.digest([scope.project, scope.root, name, a["handle"], param])
        row = self.journal.anywhere(rid)
        if row is not None:
            return dict(self._repeated(row, rid, digest), repeated=True)
        if self.busy:
            raise Denied("E720", "a plan is being applied")
        o = self.host.child(scope, name, a["handle"])
        if (self.host.record(o) or {}).get("project") != scope.project:
            raise Denied("E731", "%s does not belong to this program" % name)
        p = o.par[param]
        if p is None or not p.isPulse:
            raise Denied("E302", "%s has no pulse %s" % (name, param))
        # Known before it happens: whatever goes wrong now, this request never presses again.
        if not self.journal.begin(session, rid, digest, scope.project, scope.root, 1)[0]:
            raise Unresolved("request %s has no final result" % rid)
        p.pulse()
        r = {"request_id": rid, "plan_hash": digest, "outcome": "applied", "results": [{"index": 0, "ok": True, "name": name, "param": param}]}
        self.journal.finish(session, rid, "applied", r)
        return r

    # ---- requests that came before

    def _known(self, a):
        """The journal row of a request that came before. A new one is noted, and has None."""
        rid, plan_hash, session = a["request_id"], a["plan_hash"], a["session"]
        if not re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", rid) or not re.fullmatch(r"[0-9a-f]{64}", plan_hash):
            raise Denied("E701", "malformed request id or hash")
        ops = a["plan"].get("operations")
        if session != self.host.session:
            row = self.journal.find(session, rid)
            if row is None:
                raise Denied("E712", "the session has ended; take a new snapshot")
            return row
        fresh, row = self.journal.begin(session, rid, plan_hash, str(a["project"]), str(a["root"]), len(ops) if isinstance(ops, list) else 0)
        return None if fresh else row

    @staticmethod
    def _repeated(row, rid, plan_hash):
        if row["plan_hash"] != plan_hash:
            raise Denied("E711", "request id %s was used for another plan" % rid)
        if row["receipt"]:
            return canon.loads(row["receipt"])
        if row["state"] == "canceled":
            raise Denied("E710", "this request was declared not applied and can no longer run")
        raise Unresolved("request %s has no final result; ask for its status" % rid)

    # ---- checks, without any change to the project

    def _check(self, a, plan):
        scope = self._envelope(a, plan)
        self._operations(plan["operations"])
        missing = set(plan["approvals_required"]) - set(plan["approvals"])
        if missing:
            raise Denied("E731", "the plan needs the approval `%s`" % sorted(missing)[0])
        return prepare(self.host, scope, plan, self._view(scope, plan))

    def _envelope(self, a, plan):
        """The request and the plan mean the same, and this host. Returns the managed component."""
        check_shape(plan, form.PLAN_KEYS, "the plan", ("opened",))
        if plan["format"] != form.PLAN or a["protocol"] != "tdl.host/1":
            raise Denied("E701", "unsupported plan format or protocol")
        if canon.digest(plan) != a["plan_hash"]:
            raise Denied("E710", "the plan does not match its hash")
        for k in ("session", "project", "root", "target", "base_revision"):
            if plan[k] != a[k]:
                raise Denied("E712", "the request and the plan name a different %s" % k)
        try:
            scope = Scope(plan["project"], plan["root"], _opened(plan))
        except SettingsError as e:
            raise Denied("E712", str(e)) from None
        facts = self.host.facts()
        if plan["build"] != facts["build"]:
            raise Denied("E401", "this host is build %s, the plan was made for %s" % (facts["build"], plan["build"]))
        if plan["synthetic_identity"]:
            raise Denied("E712", "the plan was made from a document")
        return scope

    def _operations(self, ops):
        most = self.settings.limits["operations"]
        if not ops:
            raise Denied("E801", "the plan has no operations")
        if len(ops) > most:
            raise Denied("E701", "the plan has %d operations, the limit is %d" % (len(ops), most))
        for i, o in enumerate(ops):
            kind = o.get("kind") if isinstance(o, dict) else None
            if kind not in form.OP_KEYS:
                raise Denied("E701", "operation %d has an unknown kind" % i)
            check_shape({k: v for k, v in o.items() if k != "kind"}, form.OP_KEYS[kind], "operation %d" % i, ("before_mode",) if kind == "SetParam" else ())

    def _view(self, scope, plan):
        """The network as it is now, if it is still the one that was planned for."""
        problem = self.host.root_problem(scope)
        if problem:
            raise Denied("E712", "%s %s" % (scope.root, problem))
        view = snapshot.build(self.host, scope, self.settings.limits)
        if plan["root_object"] != view.snapshot["root_object"]:
            raise Denied("E712", "the managed component is another object now")
        current = view.is_at(plan["base_revision"])
        taken = [o for o in plan["operations"] if o["kind"] == "AdoptNode"]
        may_adopt(self.host, scope, view, taken, set(plan["approvals"]))
        view.claim(scope, taken)
        for i, p in plan["preconditions"].items():
            o, same = view.owned.get(i), ("name", "class", "handle", "owner")
            if o is None or not isinstance(p, dict) or any(p.get(k) != o[k] for k in same):
                raise Denied("E712", "%s is not the operator that was planned for" % i)
            if p.get("inside") is not None and p["inside"] != o.get("inside"):
                raise Denied("E710", "somebody added or removed operators inside %s after planning, and they would be lost" % o["name"])
            for name, digest in (p.get("content") or {}).items():
                if name not in view.objects or canon.digest(view.objects[name]["content"]) != digest:
                    raise Denied("E710", "somebody wrote into %s after planning, and that would be lost" % name)
        if not current:
            raise Denied("E710", "the network changed after planning")
        return view
