"""Components from files: keeps the files of clients, loads them, and tells what a file gave from what a person moved."""
import hashlib
import math
import time

from . import reading, shapes
from .rules import KEY, HostError, first_users


class Files(dict):
    """The files that clients gave in this session, by hash. Kept as `host.files`; others only ask whether one is there."""

    def __init__(self):
        super().__init__()
        # By hash: since when a file waits for a request, and what the component in it looks like.
        self.since, self.looks = {}, {}


def keep(host, sha, data, limits):
    """Remembers a file until a request uses it. One that another request may still wait for never makes room for a new one."""
    files, now = host.files, time.monotonic()
    rest = {k: v for k, v in files.items() if k != sha}
    age = lambda k: now - files.since.get(k, -math.inf)  # noqa: E731
    while rest and (len(rest) >= limits["files"] or sum(map(len, rest.values())) + len(data) > limits["files_bytes"]):
        old = max(rest, key=age)
        if age(old) < 600:
            raise HostError("the bridge holds %d files for changes that were not applied yet; send again in ten minutes" % len(rest))
        rest.pop(old)
    for k in files.keys() - rest.keys():
        del files[k]
        files.since.pop(k, None)
    files[sha], files.since[sha] = data, now


def release(host, sha):
    """The file did what it was kept for, so it may go when the room is needed."""
    host.files.since.pop(sha, None)


def load(host, up, sha):
    """A new component from a file. This is the only place that loads one."""
    data = host.files.get(sha)
    if data is None:
        raise HostError("the bridge does not have this file any more; send again")
    if hashlib.sha256(data).hexdigest() != sha:
        raise HostError("the file does not have the hash that was approved")
    before = {c.id for c in up.children}
    try:
        o = up.loadByteArray(bytearray(data), unwired=True)
        new = [c for c in up.children if c.id not in before]
        if o is None or [c.id for c in new] != [o.id] or not o.isCOMP:
            raise HostError("the file does not hold exactly one component")
        # A component that was saved from a project of ours is a new one here.
        o.unstore(KEY)
        o.tags = {t for t in o.tags if not str(t).startswith("tdl:")}
        return o
    except Exception as e:
        for c in list(up.children):
            if c.id not in before and c.valid:
                c.destroy()
        if isinstance(e, HostError):
            raise
        raise HostError("TouchDesigner cannot load the file: %s" % e) from None


def start_values(host, o):
    """Parameters that a file itself sets, so that a later change by a person can be told from them."""
    up = o.parent()
    return {p.name: reading.driver(host, up, p) for p in o.pars("*") if reading.holds_value(host, p) and not reading.rests(host, p)}


def probe_tox(host, sha):
    """Shape of the component in a file, and its public side in the form of a catalog. Tried once per session, inside the bridge."""
    looks = host.files.looks
    if sha not in looks:
        home = shapes.pen(host)
        o = load(host, home, sha)
        try:
            looks[sha] = {"about": _about(o), "shape": shapes.shape_of(o)}
        finally:
            shapes.clean(home)
    return looks[sha]


def _about(o):
    family = lambda x: "" if x is None else x.family  # noqa: E731
    ins, outs = [family(c.inOP) for c in o.inputConnectors], [family(c.outOP) for c in o.outputConnectors]
    return {
        "class": o.OPType, "inputs": ins, "outputs": outs,
        "interface": {
            "label": str(o.label), "family": o.family, "custom": True, "min_inputs": 0, "max_inputs": len(ins), "outputs": len(outs),
            "params": {p.name: shapes.declare(p) for p in o.pars("*") if p.isCustom and p.style != "Header"},
        },
    }  # fmt: skip


def public(host, o, r, users):
    """Custom parameters of a component from a file: kind, whether somebody moved them, who reads them."""
    start, up, out = r["tox"]["start"], o.parent(), {}
    for p in o.customPars:
        if p.style == "Header" or p.name not in r["tox"]["names"]:
            continue
        out[p.name] = {
            "type": shapes.declare(p)["type"], "style": str(p.style), "moved": reading.holds_value(host, p) and moved_from(host, up, p, start),
            "used": first_users(users, p.name), "driver": reading.driver(host, up, p),
        }  # fmt: skip
    return out


def moved_from(host, up, p, start):
    """Whether a parameter holds something else than what the file gave it."""
    return reading.driver(host, up, p) != start[p.name] if p.name in start else not reading.rests(host, p)


def origin(o, text, kind, start, names):
    return {"text": text, "class": kind, "start": start, "names": names, "inside": shapes.inside(o)}
