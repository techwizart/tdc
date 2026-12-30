"""Networks as they look in the editor, whoever made them: where operators stand, what connects them, and how to move them. Evaluates nothing, and changes
nothing but places."""
import fnmatch
import re
import time

from . import reading, uses
from .rules import SYSTEM, HostError, place

NOTE = "annotateCOMP"
# What reads the places of operators, so that moving them may change what it does.
PLACES = re.compile(r"\bnode(X|Y|CenterX|CenterY|Width|Height)\b")


def _box(o):
    return [int(o.nodeX), int(o.nodeY), int(o.nodeWidth), int(o.nodeHeight)]


def _closed(host, o):
    """Why nobody should sort what is in a component, or None."""
    if o.path in SYSTEM or host.bridge is not None and host.bridge.valid and o.path == host.bridge.path:
        return "belongs to TouchDesigner or the bridge"
    if getattr(o, "isPrivate", False):
        return "is private"
    if reading.is_clone(host, o):
        return "is a clone, so it follows its master"
    return None


def _reads_places(o, texts):
    """Whether moving operators may change what this one does. An OP Execute DAT can wait for just that."""
    p = o.par["uichange"] if o.OPType == "opexecuteDAT" else None
    return p is not None and bool(p.val) or any(PLACES.search(t) for t in texts)


def _references(o, names, constants, texts):
    """The neighbours that the parameters of an operator name, in constants and in the quoted words of expressions."""
    found, home = set(), o.parent().path.rstrip("/") + "/"
    for word in [*constants, *(q for t in texts for q in uses.QUOTED.findall(t))]:
        path = place(o.path, word)
        if path is None or not path.startswith(home):
            continue
        first = path[len(home):].split("/")[0]
        found.update(fnmatch.filter(names, first) if uses.WILD.search(first) else {first} & names)
    return sorted(found - {o.name})


def read(host, paths, milliseconds):
    """These networks, as far as the time allows, and the paths that are left. The first one is always read, so that whoever asks again comes to an end."""
    end, out = time.monotonic() + milliseconds / 1000, []
    for i, path in enumerate(paths):
        if i and time.monotonic() >= end:
            return {"networks": out, "left": paths[i:]}
        home = host.td.op(path)
        if home is None or not home.isCOMP:
            raise HostError("there is no component %s" % path)
        out.append(_network(host, home))
    return {"networks": out, "left": []}


def _network(host, home):
    kids = reading.everything(home)
    names, rows = {o.name for o in kids}, []
    for o in sorted(kids, key=lambda o: o.name):
        row = {"name": o.name, "type": o.OPType, "box": _box(o)}
        constants, texts = ([], []) if o.OPType == NOTE else uses.said(host, o)
        wires = [[w.owner.name, w.index, c.index] for c in o.inputConnectors for w in c.connections if w.owner.name in names]
        extra = {
            "wires": wires, "slots": len(o.inputConnectors), "outs": len(o.outputConnectors), "above": [x.name for x in reading.above(o)],
            "dock": o.dock.name if o.dock is not None and o.dock.name in names else None,
            "refs": _references(o, names, constants, texts),
            "reads_places": _reads_places(o, [*texts, uses.code(host, o)]),
        }  # fmt: skip
        if o.OPType == NOTE:
            row["note"] = str(o.par.Titletext if o.par["Titletext"] is not None else "")
        elif o.isCOMP and o.children:
            closed = _closed(host, o)
            extra.update({"closed": closed} if closed else {"inside": True})
        rows.append(dict(row, **{k: v for k, v in extra.items() if v}))
    return {"path": home.path, "operators": rows}


def move(host, moves):
    """Gives operators new boxes, `{path of the component: {name: [box that was seen, new box]}}`. One that stands elsewhere by now was moved by
    somebody, and stays. Only annotations change their size."""
    moved, kept, gone = 0, [], []
    for path, rows in moves.items():
        home = host.td.op(path)
        here = {o.name: o for o in reading.everything(home)} if home is not None and home.isCOMP else {}
        for name, (seen, to) in rows.items():
            o = here.get(name)
            at = path.rstrip("/") + "/" + name
            if o is None:
                gone.append(at)
            elif _box(o) != seen:
                kept.append(at)
            else:
                o.nodeX, o.nodeY = to[:2]
                if o.OPType == NOTE:
                    o.nodeWidth, o.nodeHeight = to[2:]
                moved += 1
    return {"moved": moved, "kept": kept, "gone": gone}
