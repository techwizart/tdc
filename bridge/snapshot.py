"""tdl.snapshot/1 of a managed root and its revision, computed here and never taken from the client."""
from . import canon
from .introspect import ROOT

FORMAT = "tdl.snapshot/1"
PROJECTION = "tdl.projection/1"
HASHED = ("name", "class", "handle", "owner", "logical_id", "inputs", "params", "defaults_observed", "content", "consumers")


class View:
    """A snapshot together with facts that only the host needs."""

    def __init__(self, snapshot, references, utilities, controls=None):
        self.snapshot, self.references, self.utilities = snapshot, references, utilities
        # Who outside the program reads a control, by the name of its parameter.
        # None: the project is too large to search, so nobody knows.
        self.controls = controls
        self.objects = {o["name"]: o for o in snapshot["objects"]}
        self.owned = {o["logical_id"]: o for o in snapshot["objects"] if o["logical_id"] is not None}
        self.revision = revision(snapshot)

    def names(self):
        return {i: o["name"] for i, o in self.owned.items()}


def build(host, scope, limits):
    facts = host.facts()
    problem = host.root_problem(scope)
    if problem:
        raise RuntimeError("%s %s" % (scope.root, problem))
    if host.root(scope) is None:
        # Nothing there yet. The first plan creates it, so it reads as an empty component of this project.
        return View(_document(host, scope, facts, []), {}, [], {})
    objects, utilities = host.children(scope, limits["objects"])
    owned = {o["name"] for o in objects if o["logical_id"] is not None and o["name"] != ROOT}
    found = host.consumers(scope, owned, limits["scan_operators"])
    for o in objects:
        o["consumers"] = [] if o["name"] == ROOT else None if found is None else sorted(found[0][o["name"]] | found[1][o["name"]])
    root = host.root(scope)
    for o in objects:
        x = root.op(o["name"]) if o["name"] != ROOT else None
        r = host.record(x) if o["logical_id"] is not None and x is not None else None
        if r and r.get("tox"):
            o["interface"] = host._public(x, r, None if found is None else found[2])
    s = _document(host, scope, facts, objects)
    if utilities:
        s["opaque"] = {"utilities": utilities}
    return View(s, None if found is None else found[1], utilities, None if found is None else found[2])


def _document(host, scope, facts, objects):
    return {
        "format": FORMAT,
        "build": facts["build"],
        "platform": facts["platform"],
        "root": scope.root,
        "project": scope.project,
        "session": host.session,
        "complete": True,
        "synthetic_identity": False,
        "root_object": host.root_object(scope),
        "objects": objects,
    }


def revision(s):
    rows = []
    for o in sorted(s["objects"], key=lambda o: o["name"].encode("utf-8")):
        row = {k: o.get(k) for k in HASHED}
        row["opaque"] = o.get("opaque")
        rows.append(row)
    p = {
        "projection": PROJECTION,
        "build": s["build"],
        "root": s["root"],
        "project": s["project"],
        "complete": s["complete"],
        "synthetic": s["synthetic_identity"],
        "root_object": s.get("root_object"),
        "objects": rows,
    }
    if s.get("platform") is not None:
        p["platform"] = s["platform"]
    return canon.digest(p)
