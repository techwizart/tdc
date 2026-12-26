"""tdl.snapshot/1 of a managed root and its revision, computed here and never taken from the client."""
from . import canon
from .rules import ROOT

FORMAT = "tdl.snapshot/1"
# What the revision covers. The first one has every content as well, so a script that goes on writing into a table makes each plan stale. The second
# one leaves contents out: `feasible` compares those that a plan promises, writes or removes. A client that does not know the second one hashes the first.
PROJECTIONS = ("tdl.projection/1", "tdl.projection/2")
HASHED = ("name", "class", "handle", "owner", "logical_id", "inputs", "params", "defaults_observed", "consumers")


class View:
    """A snapshot together with facts that only the host needs."""

    def __init__(self, snapshot, references, utilities, controls=None):
        self.snapshot, self.references, self.utilities = snapshot, references, utilities
        # Who outside the program reads a control, by the name of its parameter.
        # None: the project is too large to search, so nobody knows.
        self.controls = controls
        self.objects = {o["name"]: o for o in snapshot["objects"]}
        self.owned = {o["logical_id"]: o for o in snapshot["objects"] if o["logical_id"] is not None}
        self._revision = None

    @property
    def revision(self):
        """Made when somebody asks: it is a hash of everything, and an answer to a client needs none."""
        if self._revision is None:
            self._revision = revision(self.snapshot)
        return self._revision

    def is_at(self, wanted):
        """Whether a plan that names this revision was made for the network as it is here. An older client hashes the first projection."""
        return wanted == self.revision or wanted == revision(dict(self.snapshot, projection=PROJECTIONS[0]))

    def claim(self, scope, taken):
        """From here on the view shows operators that a plan takes over as ones of the program. Ask for its revision before."""
        for o in taken:
            row = self.objects.get(o["name"])
            if row is not None:
                self.owned.pop(row["logical_id"], None)
                row["logical_id"], row["owner"] = o["id"], scope.tag
                self.owned[o["id"]] = row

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
    objects, utilities, kids = host.children(scope, limits["objects"])
    owned = {o["name"] for o in objects if o["logical_id"] is not None and o["name"] != ROOT}
    found = host.consumers(scope, kids, owned, limits["scan_operators"])
    for o in objects:
        o["consumers"] = [] if o["name"] == ROOT else None if found is None else sorted(found[0][o["name"]] | found[1][o["name"]])
    # Only a component from a file says what is inside.
    for o in (o for o in objects if "inside" in o):
        x = kids[o["name"]]
        o["interface"] = host.public(x, host.record(x), None if found is None else found[2])
    s = _document(host, scope, facts, objects)
    if utilities:
        s["opaque"] = {"utilities": utilities}
    return View(s, None if found is None else found[1], utilities, None if found is None else found[2])


def _document(host, scope, facts, objects):
    return {
        "format": FORMAT,
        "projection": PROJECTIONS[1],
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
    """Of a document as a client gets it. One without a projection is of the first."""
    rows, projection = [], s.get("projection", PROJECTIONS[0])
    for o in sorted(s["objects"], key=lambda o: o["name"].encode("utf-8")):
        row = {k: o.get(k) for k in HASHED}
        row["opaque"] = o.get("opaque")
        if projection == PROJECTIONS[0]:
            row["content"] = o.get("content")
        elif row["opaque"]:
            row["opaque"] = {k: v for k, v in row["opaque"].items() if k != "cells"} or None
        rows.append(row)
    p = {
        "projection": projection,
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
