"""The host: identity, ownership and the managed root of one TouchDesigner process. Every method runs on the main thread and returns plain data.

Calling rule: the modules that `Host` binds below call `host.f(...)` for what this file defines and `module.f(host, ...)` for what one of them defines.
Everybody else calls `host.f(...)` only.

Only this module and those that it binds touch operators. API facts used here come from the offline help and the TDI stubs of build
2025.33550. They were not observed.
"""
try:
    from . import panel, reading, shapes, toxfile, upgrade, uses, writing
except ImportError as e:
    # An installer that was loaded before an upgrade copies the new files, but only those that it knows.
    raise ImportError("modules of the bridge are missing (%s); restart TouchDesigner, then run install.install() again" % e) from e
from .rules import INSIDE, KEY, ROOT, HostError
from .rules import carries, fate, gift, load_token, make_token  # noqa: F401 - used from here by the runtime and the tests

# Handle of a managed component that does not exist yet.
NEW = "new"


class Host:
    def __init__(self, td, bridge, session):
        self.td, self.bridge, self.session = td, bridge, session
        # What two of the modules below remember for this session.
        self.learned, self.files = shapes.Learned(), toxfile.Files()
        # Operators by number, handles by claim (root, project, logical id), and the enumeration of parameter modes.
        self._seen, self._bound, self._modes = {}, {}, None

    # ---- process facts

    def main(self):
        if not self.td.isMainThread():
            raise RuntimeError("TouchDesigner objects belong to the main thread")

    def facts(self):
        self.main()
        app = self.td.app
        build = str(app.build)
        if "." not in build:
            build = "%s.%s" % (app.version, build)
        name = str(app.osName)
        platform = "Windows" if name.lower().startswith("win") else name
        product = str(getattr(app, "product", ""))
        return {"build": build, "platform": platform, "product": product, "modeled": product not in ("TouchDesigner", "TouchPlayer", "TouchEngine")}

    def modes(self):
        """The enumeration of parameter modes, taken from a parameter: the help shows it only as a global name in DATs."""
        if self._modes is None:
            self._modes = type(self.td.op("/").pars("*")[0].mode)
        return self._modes

    # ---- identity

    def handle(self, o):
        """Session-scoped instance identity. A new object that reuses a number gets a new generation."""
        n = o.id
        known = self._seen.get(n)
        if known is None:
            self._seen[n] = known = (o, 0)
        elif not known[0].valid:
            self._seen[n] = known = (o, known[1] + 1)
        return "%s:%d" % (self.session, n) + (".%d" % known[1] if known[1] else "")

    def bind(self, scope, logical, o):
        """From now on the claim to be the operator `logical` of the program belongs to this object. Returns its handle."""
        self._bound[(scope.root, scope.project, logical)] = h = self.handle(o)
        return h

    def forget(self, scope, logical):
        self._bound.pop((scope.root, scope.project, logical), None)

    def record(self, o):
        r = o.storage.get(KEY)
        return dict(r) if isinstance(r, dict) else None

    def _claiming(self, objects, scope):
        """The operators that say of themselves that they belong to the program, with their records."""
        rows = ((o, self.record(o)) for o in objects)
        return [(o, r) for o, r in rows if r is not None and r.get("project") == scope.project and scope.tag in o.tags and isinstance(r.get("id"), str)]

    def _claims(self, rows, scope):
        """Logical id per operator, for claims that are beyond doubt, and the reason for every other claim."""
        by_id = {}
        for o, r in rows:
            by_id.setdefault(r["id"], []).append((o, r))
        good, doubt = {}, {}
        for o, r in rows:
            bound = self._bound.get((scope.root, scope.project, r["id"]))
            if r.get("session") == self.session:
                ok = r.get("op") == o.id
                why = "copied"
            elif bound is not None:
                ok = bound == self.handle(o)
                why = "copied"
            else:
                # First sight after the project was opened again: only a claim without a rival is taken.
                ok, why = len(by_id[r["id"]]) == 1, "claimed twice"
            if ok:
                good[o.id] = r["id"]
                self.bind(scope, r["id"], o)
            else:
                doubt[o.id] = why
        return good, doubt

    def operators(self, root, scope):
        """Every operator of the root by name, and the claims. The contents of a component that the program made belong
        to it, with the name `component/operator`. What is inside other components is not followed."""
        found, open_ = {o.name: o for o in root.children}, {}
        rows = self._claiming(found.values(), scope)
        while True:
            # Again with everything found deeper, because a rival of an earlier claim may be there.
            good, doubt = self._claims(rows, scope)
            shown = lambda n, o: good.get(o.id, "").endswith(INSIDE) or n in scope.opened and o.id not in good and self.closed(o) is None  # noqa: E731
            more = {n: o for n, o in found.items() if n not in open_ and o.isCOMP and shown(n, o)}
            if not more:
                return found, good, doubt, open_
            open_.update(more)
            deeper = {"%s/%s" % (n, x.name): x for n, o in more.items() for x in o.children}
            found.update(deeper)
            rows += self._claiming(deeper.values(), scope)

    def closed(self, o):
        """Why nobody but its maker decides about what is in a component, or None. Such a one can only be taken over as one operator."""
        if o.isPrivate:
            return "it is private"
        if (self.record(o) or {}).get("tox"):
            return "it comes from a file"
        for name, why in (("clone", "it is a clone"), ("externaltox", "TouchDesigner loads it from a file")):
            p = o.par[name]
            if p is not None and (p.mode != self.modes().CONSTANT or str(p.val or "").strip()):
                return why
        return None

    # ---- root

    def root(self, scope):
        self.main()
        return self.td.op(scope.root)

    def root_problem(self, scope):
        """Why nothing can be managed there, or None. A missing component is no problem: it is created on demand."""
        self.main()
        o, path = None, ""
        for part in scope.root.split("/")[1:]:
            path += "/" + part
            x = self.td.op(path)
            if x is None:
                break
            o = x
            if not o.isCOMP:
                return "cannot be used: %s is not a component" % o.path
        if self.bridge is not None and self.bridge.valid and o is not None:
            a, b = o.path + "/", self.bridge.path + "/"
            if a.startswith(b) or b.startswith(scope.root + "/"):
                return "overlaps the bridge"
        if o is not None:
            if o.isPrivate or o.lock:
                return "cannot be used: %s is locked" % o.path
            p = o.par["clone"]
            if p is not None and not p.isDefault:
                return "cannot be used: %s is a clone" % o.path
        return None

    def root_object(self, scope):
        o = self.root(scope)
        return {"handle": NEW if o is None else self.handle(o), "owner": scope.tag}

    def create_root(self, scope):
        """The component with everything above it that is missing."""
        up, path = self.td.op("/"), ""
        for part in scope.root.split("/")[1:]:
            path += "/" + part
            o = self.td.op(path)
            if o is None:
                o = up.create("baseCOMP", part)
                if o.name != part:
                    got = o.name
                    o.destroy()
                    raise HostError("TouchDesigner named the new component %s instead of %s" % (got, part))
            up = o

    def child(self, scope, name, handle=None):
        """The operator itself. Stays inside this call; the caller must not keep it."""
        root = self.root(scope)
        if name == ROOT and root is not None:
            if handle is not None and self.handle(root) != handle:
                raise HostError("%s is another object now" % root.path)
            return root
        o = root.op(name) if root is not None else None
        if o is None or o.path != root.path + "/" + name:
            raise HostError("%s is gone" % name)
        if handle is not None and self.handle(o) != handle:
            raise HostError("%s is another object now" % name)
        return o

    # ---- the record of an operator

    def mark(self, o, scope, extra):
        r = {"v": 1, "project": scope.project, "session": self.session, "op": o.id, "assigned": {}}
        r.update(extra)
        o.store(KEY, r)
        o.tags = set(o.tags) | {scope.tag}
        if scope.tag not in o.tags or self.record(o) != r:
            raise HostError("ownership of %s could not be recorded" % o.path)

    def unmark(self, o, scope):
        self.main()
        o.unstore(KEY)
        o.tags = set(o.tags) - {scope.tag}

    def assign(self, o, name, value):
        """Notes in the record that the program sets a field, or with None that it does not any more."""
        self.assign_all(o, {name: value})

    def assign_all(self, o, fields):
        r = self.record(o)
        assigned = {k: v for k, v in {**(r.get("assigned") or {}), **fields}.items() if v is not None}
        if assigned != r.get("assigned"):
            r["assigned"] = assigned
            o.store(KEY, r)

    # ---- adoption

    def owner_of(self, o, scope):
        """Who has a claim to an operator that a plan wants to take over, or None. Reads only. The mark on a copy of one of ours counts for nothing."""
        if o.replicator is not None:
            return "the Replicator %s, which makes it again" % o.replicator.path
        if o.dock is not None:
            return "%s, at which it is docked" % o.dock.path
        r = self.record(o)
        project = r.get("project") if r else next((t[4:] for t in o.tags if t.startswith("tdl:")), None)
        return None if project in (None, scope.project) else "the project %s" % project

    def take_over(self, scope, name, handle, logical):
        """Makes an operator of a person one of the program, as a step of a plan. Only its mark changes."""
        o = self.child(scope, name, handle)
        owner = self.owner_of(o, scope)
        if owner:
            raise HostError("%s belongs to %s" % (name, owner))
        r = self.record(o) or {}
        if r.get("id") != logical or r.get("session") != self.session or r.get("op") != o.id:
            # What the program had set on it before, in an earlier session, stays noted. A copy starts without such notes.
            kept = {k: v for k, v in r.items() if k in ("assigned", "controls", "blocks", "kids")} if r.get("id") == logical else {}
            self.mark(o, scope, dict(kept, id=logical, adopted=True))
        return self.bind(scope, logical, o)

    def adopt(self, scope, name, logical):
        """The same from the local console, for one operator without contents."""
        o = self.child(scope, name)
        if self.record(o) is not None or any(t.startswith("tdl:") for t in o.tags):
            raise HostError("%s already carries an owner" % name)
        # Its present values become explicit, so that they read back even where they equal a default.
        self.mark(o, scope, {"id": logical, "adopted": True})
        return self.handle(o)

    # ---- the rest of the interface: functions of these modules with the host as first argument

    children, notes_of_people, look = reading.children, reading.notes_of_people, reading.look
    consumers = uses.consumers
    shape, probe, switches, classes = shapes.shape, shapes.probe, shapes.switches, shapes.classes
    describe, detail = shapes.describe, shapes.detail
    keep, release, probe_tox, public = toxfile.keep, toxfile.release, toxfile.probe_tox, toxfile.public
    upgrade_needs, replace = upgrade.upgrade_needs, upgrade.replace
    ownership, control_needs = panel.ownership, panel.control_needs
    create, delete, rename, arrange = writing.create, writing.delete, writing.rename, writing.arrange
    set_param, set_inputs, set_text = writing.set_param, writing.set_inputs, writing.set_text
    switch, manage = writing.switch, writing.manage
