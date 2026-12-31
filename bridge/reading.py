"""Reads operators: the form in which a snapshot lists them, digests of their state, and observation, which cooks one if a person asks for that."""
import base64
import json
import math
import re
import time

from . import canon, shapes
from .rules import CONTROLS, EMPTY, FLAG, INITIAL, INSIDE, KEY, LOOKS, ROOT, SWITCHES, TOX, UNDER, HostError, inward, within

# Which parameter page a person looks at. That is no edit.
VIEW = "pageindex"
# Flags that change what a network does. Whether a viewer is open is only a look.
FLAGS = ("bypass", "lock", "display", "render", "allowCooking")
# Largest table that a snapshot holds, in cells.
CELLS = 20000
# Largest picture that is sent, and the largest image that is made smaller for one, in pixels: TouchDesigner stands still meanwhile.
PICTURE = (1280, 720)
SCALED = 7680 * 4320


def flag(o, name):
    """Value of a switch, or None for an operator that does not have it."""
    try:
        v = getattr(o, name)
    except Exception:  # noqa: BLE001 - which error TouchDesigner raises is not documented
        return None
    return None if v is None else bool(v)


def look_of(o, name):
    """The comment as it is, the color as a program writes it."""
    return str(o.comment or "") if name == "comment" else "#%02x%02x%02x" % tuple(round(max(0.0, min(1.0, x)) * 255) for x in tuple(o.color)[:3])


def local(root, other):
    return other.path[len(root.path) + 1:] if other.path.startswith(root.path + "/") else other.path


def rests(host, p):
    """Whether one parameter holds its default, which may be an expression. `isDefault` speaks for a whole group, such as the three numbers of a color."""
    mode = host.modes()
    usual = getattr(p, "defaultMode", mode.CONSTANT)
    if p.mode == mode.EXPRESSION:
        return usual == mode.EXPRESSION and p.expr == p.defaultExpr
    return p.mode == mode.CONSTANT and (p.isDefault or usual == mode.CONSTANT and p.val == p.default)


def driver(host, root, p, assigned=None):
    """Host form of a parameter. Reads what was authored; evaluates nothing."""
    mode = host.modes()
    if p.mode == mode.EXPRESSION:
        return {"mode": "expression", "expr": str(p.expr)}
    if p.mode == mode.BIND:
        return {"mode": "bind", "expr": str(p.bindExpr)}
    if p.mode == mode.EXPORT:
        return _export(root, p)
    if p.mode != mode.CONSTANT:
        return {"mode": "unknown", "text": str(p.mode)}
    v = _constant(root, p)
    if isinstance(v, float):
        if not math.isfinite(v):
            return {"mode": "unknown", "text": repr(v)}
        # What the program wrote, if TouchDesigner stores it with less precision.
        pair = (assigned or {}).get(p.name)
        if isinstance(pair, (list, tuple)) and len(pair) == 2 and pair[1] == v:
            v = pair[0]
    return {"mode": "constant", "value": v}


def _export(root, p):
    source, by = p.exportSource, p.exportOP
    index = getattr(source, "index", None)
    if by is not None and by.isCHOP and isinstance(index, int):
        return {"mode": "export", "source": local(root, by), "channel": index}
    return {"mode": "foreign_export", "by": None if by is None else by.path}


def _constant(root, p):
    """The value as JSON can hold it, with operators as names from the root."""
    v = p.val
    if hasattr(v, "path") and hasattr(v, "isCOMP"):
        v = local(root, v)
    elif p.isOP and isinstance(v, (list, tuple)):
        v = " ".join(local(root, x) if hasattr(x, "path") else str(x) for x in v)
    elif p.isOP and isinstance(v, str):
        v = inward(root.path, p.owner.path, v)
    if p.isToggle:
        return bool(v)
    if v is None:
        return ""
    if isinstance(v, (bool, float)):
        return v
    return int(v) if isinstance(v, int) else str(v)


def inputs(root, o):
    out = []
    for c in o.inputConnectors:
        wires = c.connections
        out.extend({"src": local(root, w.owner), "out": w.index} for w in wires)
        if not wires:
            out.append(None)
    while out and out[-1] is None:
        out.pop()
    return out


def above(o):
    """The components from whose bottom a wire leads to the top of this one. A component has one at most."""
    return [w.owner for c in o.inputCOMPConnectors for w in c.connections] if o.isCOMP else []


def content(host, o):
    """The text of an operator that somebody writes, for a table one line for each row with tabs between the cells, and what keeps that text from
    telling everything about the cells, if something does. The text is None for all other operators, and for a table that is too large to compare."""
    if not shapes.written(o):
        return None, None
    q = host.td.passive(o)
    if not o.isTable:
        return q.text, None
    if q.numRows * q.numCols > CELLS:
        return None, "too many"
    rows = [[str(c) for c in r] for r in q.rows(val=True)]
    return "\n".join("\t".join(r) for r in rows), "tabs or new lines" if any(s in c for r in rows for c in r for s in "\t\r\n") else None


def everything(o):
    """Operators directly in this one, with the annotations that `children` leaves out."""
    return [x for x in o.ops("*", includeUtility=True) if x.parent().path == o.path] if o.isCOMP else []


def state(host, o, marks=True):
    """Digest of an operator with everything a person can change about it, except its place and its look in the network editor. Without `marks`
    what the bridge itself notes on an operator does not count."""
    up, mode = o.parent(), host.modes()
    params = {}
    for p in o.pars("*"):
        if not (p.isPulse or p.isMomentary or p.style == "Header" or p.name == VIEW or p.mode == mode.CONSTANT and rests(host, p)):
            params[p.name] = driver(host, up, p)
    return canon.digest([
        o.OPType, params, controls_now(o, [p.name for p in o.customPars]), inputs(up, o), [bool(flag(o, f)) for f in FLAGS],
        sorted(str(t) for t in o.tags if marks or not t.startswith("tdl:")), {str(k): repr(v) for k, v in o.storage.items() if marks or k != KEY},
        str(host.td.passive(o).text) if o.isDAT else None, str(o.comment or ""), {c.name: state(host, c, marks) for c in everything(o)},
    ] + [local(up, x) for x in above(o)] + ["immune"] * bool(o.cloneImmune))  # fmt: skip


def factory(host, o):
    """What is left in a component of the program of what TouchDesigner put there, utility nodes too: {name: `untouched`, `changed` or `unknown`}.
    An operator that a person made in the place of one is theirs and is left out, also if it is equal. Numbers of operators hold for one
    session, so after the project was opened again nobody can tell them apart."""
    r, out = host.record(o) or {}, {}
    made, who = r.get("made") or {}, r.get("who") or {}
    for c in everything(o):
        if c.name not in made or host.record(c) is not None:
            continue
        handle, inside = who.get(c.name) or ("", "")
        known = handle.startswith(host.session + ":")
        if known and handle != host.handle(c):
            continue
        same = made[c.name] == state(host, c) and (not known or inside == tree_digest(host, c))
        out[c.name] = "changed" if not same else "untouched" if known else "unknown"
    return out


def tree_digest(host, o):
    """Digest of which operators are inside, at every depth."""
    tree = lambda x: [[host.handle(c), tree(c)] for c in sorted(everything(x), key=lambda c: c.name)]  # noqa: E731
    return canon.digest(tree(o))


def notes_of_people(host, scope, name):
    """Annotations that a person put into a component. They are not part of the network that plans describe."""
    o = host.child(scope, name)
    return sorted(set(strangers(host, o)) - {c.name for c in o.children})


def ours(o, own):
    """Names of the custom parameters that the controls of the program are, with all blocks of its sequences."""
    numbered = own.get("sequences") or {}
    return {*own.get("names", ()), *(p.name for p in o.customPars if numbered and within(numbered, p.name))}


def controls_now(o, names):
    """How the controls look now, without their positions."""
    mine = {p.name: p for p in o.customPars}
    plain = lambda x: x if isinstance(x, (bool, int, float, str)) else "" if x is None else str(x)  # noqa: E731
    rows = []
    for n in names:
        p = mine.get(n)
        if p is None:
            continue
        number = p.isNumber and not (p.isPulse or p.isMomentary or p.isToggle or p.isMenu or p.style == "Sequence")
        more = [p.normMin, p.normMax, bool(p.clampMin), bool(p.clampMax)] if number else list(p.menuNames or []) if p.isMenu else []
        if p.isMenu and list(p.menuLabels or more) != more:
            more = [more, list(p.menuLabels)]
        # How many blocks a sequence has is up to the person, like a position.
        rows.append([n, str(p.style), str(p.label), "" if p.isPulse or p.style in ("Header", "Sequence") else plain(p.default), more, str(p.page.name), str(p.help or ""),
                     str(p.enableExpr or ""), bool(p.startSection), bool(p.readOnly)])  # fmt: skip
    return rows


def opaque(host, o, r, doubt, listed):
    """What an operator has that a program cannot describe. `r` is its record or None, `listed` says that its contents are rows of their own."""
    x, assigned = {}, (r or {}).get("assigned") or {}
    # One that the program manages is a field of the operator instead.
    flags = [f for f in ("bypass", "lock") if getattr(o, f) and FLAG + f not in assigned]
    if flags:
        x["flags"] = flags
    if doubt:
        x["claim"] = doubt
    if o.docked:
        x["docked"] = sorted(d.name for d in o.docked)
    if o.replicator is not None:
        x["replicator"] = o.replicator.path
    if o.isCOMP:
        x.update(_opaque_component(host, o, r or {}, listed))
    return x


def _opaque_component(host, o, r, listed):
    x, file = {}, r.get("tox")
    # What is inside a component from a file belongs to the file, whatever happened there.
    if not file:
        found = {} if listed else factory(host, o)
        left = [] if listed else strangers(host, o, found)
        if left and not _copied(host, o):
            x["children"] = len(everything(o))
            if {found.get(n) for n in left} == {"unknown"}:
                x["reopened"] = True
        if o.isPrivate:
            x["private"] = True
    made = file["names"] if file else ours(o, r.get("controls") or {})
    extra = [p for p in o.customPars if p.name not in made]
    if extra and r and not file and not r.get("adopted"):
        # A few classes come with custom parameters. Those are no work of a person.
        usual = shapes.probe(host, o.OPType)["params"]
        extra = [p for p in extra if p.name not in usual]
    if extra:
        x["custom_parameters"] = len(extra)
    # One is a field of the operator. What stands under it says so itself.
    up = above(o)
    if len(up) > 1:
        x["component_wires"] = sorted(a.path for a in up)
    return x


def strangers(host, o, found=None):
    """Names in a component that may be the work of a person: everything but what TouchDesigner surely put there and nobody changed, and the notes of
    this project. Names, types and equal content prove nothing, and neither does `unknown`. `found` is what `factory` says, if the caller has it."""
    found, project = factory(host, o) if found is None else found, (host.record(o) or {}).get("project")
    note = lambda c: "note" in (host.record(c) or {}) and host.record(c)["project"] == project  # noqa: E731
    return sorted(c.name for c in everything(o) if found.get(c.name) != "untouched" and not note(c))


def is_clone(host, o):
    """Whether TouchDesigner fills this component from another one. Nothing is evaluated here, so only a plain name counts."""
    p, on = o.par["clone"], o.par["enablecloning"]
    constant = host.modes().CONSTANT
    return p is not None and p.mode == constant and bool(str(p.val or "").strip()) and (on is None or on.mode == constant and bool(on.val))


def _copied(host, o):
    """Whether everything in this component came from the one that it is a clone of."""
    master = o.parent().op(str(o.par["clone"].val)) if is_clone(host, o) else None
    return master is not None and master.id != o.id and _copies(host, o, master)


def _copies(host, o, master):
    """Whether everything in a component is an unchanged copy of what its master holds. The help on clones: an immune node is "untouchable and unique"
    and may "exist in a clone that does not exist in the clone master". Such a one is the work of a person at every depth, and so is one that was
    added or changed since."""
    theirs = {c.name: state(host, c, marks=False) for c in everything(master)}
    return not immune(o) and all( theirs.get(c.name) == state(host, c, marks=False) for c in everything(o))


def immune(o):
    """Names of what stays in a clone whatever its master holds."""
    return sorted(c.name for c in everything(o) if c.cloneImmune or immune(c))


def _controls_field(o, own):
    """The list of controls: the text of the program, or how they look now if somebody changed that."""
    now = controls_now(o, own["names"])
    return {"mode": "constant", "value": own["text"] if now == own["seen"] else json.dumps(now)}


def _fields(host, root, o, r, shown):
    """Parameters, controls, switches and states that a program can set, as far as they do not rest."""
    params, assigned, own = {}, r.get("assigned") or {}, r.get("controls") or {}
    if own:
        params[CONTROLS] = _controls_field(o, own)
    mine = ours(o, own) if own else ()
    for p in o.pars("*"):
        # Positions belong to the person, but for the ones that the program sets or drives itself.
        if p.isCustom and p.name in mine and p.name not in assigned:
            continue
        if p.isPulse or p.isMomentary or p.style == "Header" or p.name not in assigned and (p.name == VIEW or rests(host, p)):
            continue
        params[p.name] = driver(host, root, p, assigned)
    params.update((FLAG + f, {"mode": "constant", "value": v}) for f, v in shown.items() if FLAG + f in assigned)
    if INITIAL in assigned:
        params[INITIAL] = {"mode": "constant", "value": "filled" if factory(host, o) else EMPTY}
    if r.get("tox"):
        params[TOX] = {"mode": "constant", "value": r["tox"]["text"]}
    up = above(o)
    if len(up) == 1:
        params[UNDER] = {"mode": "constant", "value": local(root, up[0])}
    return params


def operator_row(host, root, name, o, scope, logical, doubt, listed, made):
    """One operator as a snapshot lists it. `logical` is its id if the program owns it, `made` tells what TouchDesigner put into a component."""
    r = host.record(o) if logical else None
    file = (r or {}).get("tox")
    flags = {f: v for f, v in ((f, flag(o, f)) for f in SWITCHES) if v is not None}
    looks = {f: look_of(o, f) for f in LOOKS}
    text, odd = content(host, o)
    v = {
        "name": name,
        "class": file["class"] if file else o.OPType,
        "flags": flags,
        "looks": looks,
        "handle": host.handle(o),
        "owner": scope.tag if logical else None,
        "logical_id": logical,
        "inputs": inputs(root, o),
        "params": _fields(host, root, o, r or {}, dict(flags, **looks)),
        "defaults_observed": True,
        "content": text,
        "position": [o.nodeX, o.nodeY],
    }
    if file:
        inside = shapes.inside(o)
        if file["inside"] != inside:
            v["inside_changed"] = True
        v["inside"] = canon.digest(inside)
    x = opaque(host, o, r, doubt, listed)
    if odd:
        x["cells"] = odd
    up = o.parent()
    if logical is None and up.path != root.path:
        here = made(up).get(o.name)
        if here is not None:
            x["factory"] = here
    if x:
        v["opaque"] = x
    return v


def root_row(host, root, scope):
    """The root as an operator, if the program gave it controls."""
    r = host.record(root)
    own = (r or {}).get("controls")
    if not own or r.get("project") != scope.project or not str(r.get("id")).endswith(INSIDE):
        return []
    return [{
        "name": ROOT, "class": "baseCOMP", "handle": host.handle(root), "owner": scope.tag, "logical_id": r["id"], "inputs": [],
        "params": {CONTROLS: _controls_field(root, own)},
        "defaults_observed": True, "content": None, "position": [0, 0],
    }]  # fmt: skip


def children(host, scope, limit):
    """All operators of the root, the names of utility nodes, which are not described further, and the operators themselves by name."""
    root = host.root(scope)
    kids, good, doubt, open_ = host.operators(root, scope)
    if len(kids) > limit:
        raise HostError("%s holds %d operators, the limit is %d" % (root.path, len(kids), limit))
    known = {}

    def made(up):
        # Once for each component, and not again for everything in it.
        if up.id not in known:
            known[up.id] = factory(host, up)
        return known[up.id]

    rows = [operator_row(host, root, n, o, scope, good.get(o.id), doubt.get(o.id), n in open_, made) for n, o in kids.items()]
    rows += root_row(host, root, scope)
    inside = [("", root)] + [(n + "/", o) for n, o in open_.items()]
    extra = sorted(at + x.name for at, o in inside for x in o.ops("*", includeUtility=True) if x.parent().path == o.path and at + x.name not in kids)
    return sorted(rows, key=lambda r: r["name"]), extra, kids


def holds_value(host, p):
    """Whether a parameter holds something that can be lost. A button does if an expression or a bind presses it."""
    if p.isPulse or p.isMomentary:
        return p.mode != host.modes().CONSTANT
    return p.style not in ("Header", "Sequence") and p.name != VIEW


def look(host, scope, name, samples, cook, preview):
    """What a person would look at: errors, cook times, control positions, and on request some samples or a small picture."""
    o = host.child(scope, name)
    if cook:
        o.cook(force=True)
    r = host.record(o) or {}
    v = {
        "name": name,
        "class": (r.get("tox") or {}).get("class", o.OPType),
        "handle": host.handle(o),
        "errors": str(o.errors() or "")[:4000],
        "warnings": str(o.warnings() or "")[:4000],
        "script_errors": script_errors(o),
        "cook": {"total": o.totalCooks, "frame": o.cookAbsFrame, "cpu_ms": o.cpuCookTime, "forced": bool(cook)},
    }
    made = ours(o, r.get("controls") or {}) if o.isCOMP else ()
    if made:
        # Where the controls stand now, which no plan ever compares.
        root = host.root(scope)
        v["controls"] = {p.name: driver(host, root, p) for p in o.customPars if p.name in made and not (p.isPulse or p.isMomentary or p.style in ("Header", "Sequence"))}
    # Operators with shaders say here which line is wrong. Their warning only says that something is.
    compiled = getattr(o, "compileResult", None)
    if compiled and (v["errors"] or v["warnings"]):
        v["compile"] = str(compiled)[:4000]
    q = host.td.passive(o)
    if o.isCHOP and samples:
        v.update(channels=_channels(q, samples), samples=q.numSamples, rate=q.rate)
    if o.isTOP:
        v["size"] = [q.width, q.height]
    if preview:
        v.update(_picture(o, q))
    return v


def count(host, o):
    """How often an operator cooked until now, and when now is. The frame is that of the timeline, which also counts frames that were skipped under load."""
    return {"seconds": time.monotonic(), "frame": host.td.absTime.frame, "cooks": o.totalCooks}


def script_errors(o):
    """Errors in the Python code of an operator that `errors` does not tell. As observed in 2025.33230, an exception in a callback is noted at the DAT that
    holds the code, and nothing at the operator that runs it. It stays there until the code changes or somebody clears it, and appears again as a warning."""
    p = o.par["callbacks"]
    # Nothing is evaluated here, so only a plain name counts.
    code = o.parent().op(p.val) if p is not None and isinstance(p.val, str) and p.val and p.mode.name == "CONSTANT" else None
    said, out = " ".join(str(o.errors() or "").split()), []
    for x in (o, code):
        text = str(x.scriptErrors() or "") if hasattr(x, "scriptErrors") else ""
        for m in re.split(r"(?m)^\s*(?:Error|Warning): ", text):
            m = m.strip()[:4000]
            if m and m not in out and " ".join(m.split()) not in said:
                out.append(m)
    return out[:16]


def _channels(q, samples):
    n = min(q.numSamples, samples)
    return [{"name": c.name, "values": [x if math.isfinite(x) else None for x in (float(c[i]) for i in range(n))]} for c in q.chans()[:32]]


def fitting(w, h):
    """Size of the picture of an image: the same, or as large as fits, with the same proportions."""
    k = min(1.0, PICTURE[0] / max(w, 1), PICTURE[1] / max(h, 1))
    return [w, h] if k == 1.0 else [max(1, round(w * k)), max(1, round(h * k))]


def _picture(o, q):
    """A small image of an operator, or why there is none."""
    if not o.isTOP:
        return {"preview_unsupported": "only image operators have a preview"}
    size, data = fitting(q.width, q.height), None
    if size != [q.width, q.height]:
        data = _scaled(o, size) if q.width * q.height <= SCALED else None
        if data is None and q.width * q.height > PICTURE[0] * PICTURE[1]:
            return {"preview_unsupported": "the image is larger than %dx%d; add a smaller operator and look at that" % PICTURE}
    if data is None:
        size, data = [q.width, q.height], bytes(o.saveByteArray(".jpg", quality=0.7))
    if len(data) > 1 << 20:
        return {"preview_unsupported": "the encoded image is larger than 1 MiB"}
    return {"preview_jpeg_base64": base64.b64encode(data).decode("ascii"), "preview_size": size}


def _scaled(o, size):
    """A smaller JPEG that looks like the one TouchDesigner writes, made with the libraries that come with it, or None without them. As observed in
    2025.33230, the pixels are numbers with four channels for every format, the lowest row first; the JPEG ignores alpha and cuts at 0 and 1."""
    try:
        import cv2
        import numpy
    except ImportError:
        return None
    pixels = o.numpyArray(delayed=False)
    if pixels is None:
        return None
    small = cv2.resize(pixels, tuple(size), interpolation=cv2.INTER_AREA)
    # From top to bottom, and blue, green, red. An image with fewer channels has only gray.
    order = [2, 1, 0] if len(small.shape) == 3 and small.shape[2] > 2 else None
    small = small[::-1, :, order] if order else small[::-1] if len(small.shape) == 2 else small[::-1, :, 0]
    done, data = cv2.imencode(".jpg", (numpy.clip(numpy.nan_to_num(small), 0, 1) * 255).astype("uint8"), [cv2.IMWRITE_JPEG_QUALITY, 70])
    return data.tobytes() if done else None
