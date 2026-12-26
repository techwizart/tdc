"""The controls of a component: compares its custom parameters with the list of the program and brings them there."""
import re

from . import reading
from .rules import KEY, ROOT, HostError, approval, controls, fate, first_users, in_block, limits, parts, reads, same_float, style, within

PAGE = "Controls"
# Fields of a parameter that a control sets and that return when an adopted one is given back.
LOOK = ("label", "help", "enableExpr", "startSection", "readOnly", "min", "max", "normMin", "normMax", "clampMin", "clampMax", "default")


def siblings(o, p):
    """Names of the parameters that TouchDesigner keeps together with `p`, such as the three numbers of a color."""
    if reads(p.style) not in ("XYZW", "UVW", "RGBA", "WH"):
        return [p.name]
    return [x.name for x in o.customPars if x.style == p.style and x.name[:-1] == p.name[:-1]]


def survives(host, p, k):
    """Whether what the parameter holds now is still possible for the control `k`."""
    kind, mode = k["kind"], host.modes()
    if p.mode == mode.EXPORT:
        return reads(p.style) == reads(style(k))
    if p.mode != mode.CONSTANT or kind in ("pulse", "momentary", "header"):
        return True
    number = (p.isNumber or p.isFloat or p.isInt) and not p.isToggle and not p.isMenu
    if kind in ("float", "int") or isinstance(k.get("default"), list):
        return number and _within(p.val, k) and (kind != "int" or float(p.val).is_integer())
    if kind == "toggle":
        return bool(p.isToggle)
    if kind == "pick":
        return bool(p.isOP)
    if number or p.isToggle or p.isOP:
        return False
    return kind != "choice" or p.val in k["choices"]


def _within(v, k):
    """Whether a number keeps the limits that hold, but for what single precision takes away."""
    low, high, above, below = limits(k)
    return (not above or v >= low - 1e-6 * max(1.0, abs(low))) and (not below or v <= high + 1e-6 * max(1.0, abs(high)))


def control_facts(host, o, name, rows, users):
    """Facts about every custom parameter of the component that exists or is wanted."""
    r = host.record(o) or {}
    known, driven = r.get("controls") or {}, r.get("assigned") or {}
    want = {n: k for k in rows for n in parts(k)}
    numbered = {**(known.get("sequences") or {}), **{k["name"]: 0 for k in rows if k["kind"] == "sequence"}}
    have = {p.name: p for p in o.customPars if not within(numbered, p.name)}
    out = {}
    for n in dict.fromkeys([*have, *want]):
        p, k = have.get(n), want.get(n)
        out[n] = {"exists": n in have, "origin": _origin(host, o, known, n, name == ROOT), "wanted": n in want, **_compared(host, o, p, k), "used": first_users(users, n)}
        if n in driven:
            # The program set it, so no position of a person is lost.
            out[n]["moved"] = False
        if p is not None and p.style == "Sequence" and n in numbered:
            out.update(_sequence_facts(host, o, p, k, known, driven, users, out[n]))
    # A control with several numbers is one thing: some of its parts alone cannot be taken over.
    for k in rows:
        group = [out[n] for n in parts(k)]
        foreign = [f for f in group if f["exists"] and f["origin"] != "program"]
        if foreign and not all(f["exists"] and f["fits"] for f in group):
            for f in foreign:
                f["fits"] = False
    return out


def _sequence_facts(host, o, p, k, known, driven, users, f):
    """Completes the facts `f` about a sequence, whose blocks stay together, and gives those about the parameters in blocks that stay."""
    inner = _members(o, p.name)
    moved = {x.name for x in inner if x.name not in driven and reading.holds_value(host, x) and not reading.rests(host, x)}
    shape = lambda all: sorted((n, reads(s)) for n, s in all)  # noqa: E731
    first = [(x.name, x.style) for x in inner if x.name.startswith(p.name + "0")]
    fits = k is not None and k["kind"] == "sequence" and shape(first) == shape((n, style(x)) for x in in_block(k, 0) for n in parts(x))
    # A sequence that a person made is not taken over: nobody could give it back as it was.
    fits = fits and f["origin"] == "program" and p.page.name == _page(k)
    exported = any(x.mode == host.modes().EXPORT for x in inner)
    count = (known.get("sequences") or {}).get(p.name)
    if users is not None:
        users = {p.name: {u for x in [p, *inner] for u in users.get(x.name, ())}}
    f.update(fits=fits, survives=fits, moved=bool(moved) or getattr(o.seq, p.name).numBlocks != count, exported=exported, used=first_users(users, p.name))
    if not fits:
        return {}
    keeps = {"exists": True, "origin": "program", "wanted": True, "fits": True, "survives": True, "used": []}
    return {x.name: dict(keeps, moved=x.name in moved, exported=x.mode == host.modes().EXPORT) for x in inner}


def _members(o, name):
    """The parameters in the blocks of a sequence."""
    return [p for p in o.customPars if within([name], p.name)]


def _origin(host, o, known, n, root):
    """Who made the parameter `n`, by the record of the controls."""
    if n not in known.get("names", []):
        return "program" if _from_master(host, o, n) else "person"
    taken = known.get("adopted")
    # Earlier versions took parameters of the root over without a note, so there nobody knows who made one.
    return "adopted" if n in (taken or {}) or taken is None and root else "program"


def _from_master(host, o, n):
    """Whether TouchDesigner itself gave a clone this parameter, because the program gave it to the master."""
    p = o.par["clone"]
    if p is None or p.mode != host.modes().CONSTANT or not p.val:
        return False
    master = p.val if hasattr(p.val, "path") else o.parent().op(str(p.val))
    return master is not None and n in ((host.record(master) or {}).get("controls") or {}).get("names", ())


def _compared(host, o, p, k):
    """Facts about the parameter `p`, or None, next to the control `k` that is wanted in its place, or None."""
    if p is None:
        return {"fits": False, "survives": False, "moved": False, "exported": False}
    fits = k is not None and reads(p.style) == reads(style(k)) and sorted(siblings(o, p)) == sorted(parts(k))
    return {
        "fits": fits, "survives": k is not None and bool(survives(host, p, k)), "moved": reading.holds_value(host, p) and not reading.rests(host, p),
        "exported": p.mode == host.modes().EXPORT,
    }  # fmt: skip


def ownership(host, scope, name, text, users):
    """Facts for the list `text` (or None) of the component `name`. Changes nothing. A component that does not exist has none."""
    root = host.root(scope)
    o = root if name == ROOT else root and root.op(name)
    return {} if o is None else control_facts(host, o, name, controls(text) if text is not None else [], users)


def refusal(where, n, f):
    if f["exported"] and f["origin"] == "program":
        return "%s.%s is driven by a channel export, which would be lost because the parameter has to be made again; switch the export off first" % (where, n)
    return "%s has a parameter %s already, which was made by hand and has another kind" % (where, n)


def control_needs(host, scope, name, logical, text, users, taken=()):
    """(reason why the list is impossible or None, approvals that it needs). `taken` are controls whose position the program overwrites now."""
    needs, facts = [], ownership(host, scope, name, text, users)
    for k in controls(text) if text is not None else []:
        # While a sequence is made, its first block has names without the number.
        f = facts.get(k["name"]) if k["kind"] == "sequence" else None
        if f and not (f["exists"] and f["fits"]):
            for n in [n.capitalize() for x in k["rows"] for n in parts(x)]:
                if (facts.get(n) or {}).get("exists") and fate(facts[n])[0] != "remove":
                    return "%s has a parameter %s, whose name TouchDesigner needs while it makes the sequence %s; choose another name" % (name, n, k["name"]), []
    for n, f in facts.items():
        if n in taken:
            f["survives"] = False
        what, asks = fate(f)
        if what == "refuse":
            return refusal(scope.root if name == ROOT else name, n, f), []
        if asks:
            needs.append(approval(what, logical, n))
    return None, needs


def look_of(p):
    """How a parameter looks, to give it back later."""
    plain = lambda x: x if isinstance(x, (bool, int, float, str)) else "" if x is None else str(x)  # noqa: E731
    v = {k: plain(getattr(p, k, None)) for k in LOOK}
    v["page"] = p.page.name
    if p.isMenu:
        v["menuNames"], v["menuLabels"] = list(p.menuNames or []), list(p.menuLabels or p.menuNames or [])
    return v


def give_back(o, p, v):
    """Brings back what an adopted parameter looked like. Its value stays."""
    if p.page.name != v["page"]:
        p.page = next((x for x in o.customPages if x.name == v["page"]), None) or o.appendCustomPage(v["page"])
    for k in (*LOOK, "menuNames", "menuLabels"):
        if k in v and (k in ("label", "help", "enableExpr", "startSection", "readOnly", "default") or k.startswith("menu") or p.isNumber):
            if getattr(p, k, None) != v[k]:
                setattr(p, k, v[k])


def set_controls(host, o, text, name):
    """Brings the controls of a component to the list. One that was moved keeps its position, others follow the new start value.
    What needs a yes was approved before; see `control_needs`."""
    known, driven = host.record(o).get("controls") or {}, host.record(o).get("assigned") or {}
    rows = controls(text) if text is not None else []
    facts = control_facts(host, o, name, rows, {})
    fates = {n: fate(f)[0] for n, f in facts.items()}
    bad = [n for n, x in fates.items() if x == "refuse"]
    if bad:
        raise HostError(refusal(o.path, bad[0], facts[bad[0]]))
    adopted = _hand_over(o, known, fates, name == ROOT)
    saved = {p.name: (p.mode, p.val, p.expr, p.bindExpr) for p in o.customPars if fates.get(p.name) == "remake" and p.style != "Sequence" and not reading.rests(host, p)}
    for n in [n for n, x in fates.items() if x in ("remove", "remake")]:
        p = _have(o).get(n)
        # The parts of a group go together, so one may be gone already.
        if p is not None:
            _destroy(o, p)
    pages = {x.name: x for x in o.customPages}
    made = [n for n in known.get("pages", [PAGE]) if n in pages]
    for n in dict.fromkeys(map(_page, rows)):
        if n not in pages:
            pages[n] = o.appendCustomPage(n)
            made.append(n)
    for k in rows:
        if k["kind"] == "sequence":
            _put_sequence(host, o, k, pages[_page(k)], known, driven)
        else:
            _put(host, o, k, pages[_page(k)], fates, saved, driven)
    _sort(o, rows, pages, made)
    r = host.record(o)
    r.pop("controls", None)
    left = _have(o)
    if any(n[:1].isupper() and n not in left for n in driven):
        r["assigned"] = {n: v for n, v in driven.items() if not n[:1].isupper() or n in left}
    if rows:
        names, there = [n for k in rows for x in _first(k) for n in parts(x)], {x.name for x in o.customPages}
        counts = {k["name"]: getattr(o.seq, k["name"]).numBlocks for k in rows if k["kind"] == "sequence"}
        # A person who added or removed blocks did that also after an update.
        had = known.get("sequences") or {}
        counts = {n: had[n] if fates.get(n) == "keep" and facts[n]["moved"] and n in had else c for n, c in counts.items()}
        r["controls"] = {**({"sequences": counts} if counts else {}), "text": text, "names": names, "pages": [n for n in made if n in there], "adopted": adopted, "seen": reading.controls_now(o, names)}
    o.store(KEY, r)


def _have(o):
    return {p.name: p for p in o.customPars}


def _first(k):
    """A control, and for a sequence also those in its first block."""
    return [k, *in_block(k, 0)] if k["kind"] == "sequence" else [k]


def _destroy(o, p):
    if p.style == "Sequence":
        name = p.name
        getattr(o.seq, name).numBlocks = 1
        for n in [x.name for x in _members(o, name)]:
            x = _have(o).get(n)
            if x is not None:
                x.destroy()
        p = _have(o).get(name)
    if p is not None:
        p.destroy()


def _page(k):
    return k.get("page", PAGE)


def _hand_over(o, known, fates, root):
    """Gives parameters back to the person, and notes how those look that the program takes over. Returns the notes of all that it has now."""
    adopted = dict(known.get("adopted") or {})
    # Earlier versions took parameters of the root over without a note.
    unnoted = known.get("names", []) if root and "adopted" not in known else []
    for n, p in _have(o).items():
        if fates.get(n) == "release":
            give_back(o, p, adopted.pop(n, None) or look_of(p))
        elif fates.get(n) == "adopt" or n in unnoted:
            adopted[n] = look_of(p)
    return adopted


def _put(host, o, k, page, fates, saved, driven):
    """Makes one control if it is missing, and sets all its parameters."""
    fresh = any(n not in _have(o) for n in parts(k))
    if fresh:
        getattr(page, "append" + style(k))(k["name"], label=k["label"])
    now = _have(o)
    for i, n in enumerate(parts(k)):
        p = now.get(n)
        if p is None or reads(p.style) != reads(style(k)):
            raise HostError("TouchDesigner did not make the parameter %s as %s%s" % (n, style(k), "" if p is None else ", but as " + p.style))
        set_control(host, p, k, i, fresh or fates[n] == "reset", page, n in driven)
        if n in saved:
            restore(host, p, k, saved[n])


def _put_sequence(host, o, k, page, known, driven):
    """Makes a sequence if it is missing, and sets the parameters of all its blocks. Blocks that a person added stay."""
    name, had = k["name"], 0
    if name not in _have(o):
        page.appendSequence(name, label=k["label"])
        for x in k["rows"]:
            getattr(page, "append" + style(x))(x["name"].capitalize(), label=x["label"])
        q = getattr(o.seq, name)
        q.blockSize = len(k["rows"])
        q.numBlocks = k["default"]
    else:
        q = getattr(o.seq, name)
        had = q.numBlocks
        if had == (known.get("sequences") or {}).get(name):
            _count(host, o, q, k["default"], driven)
    now = _have(o)
    set_control(host, now[name], k, 0, False, page)
    for i in range(q.numBlocks):
        for x in in_block(k, i):
            for j, n in enumerate(parts(x)):
                p = now.get(n)
                if p is None or reads(p.style) != reads(style(x)):
                    raise HostError("TouchDesigner did not make the parameter %s as %s%s" % (n, style(x), "" if p is None else ", but as " + p.style))
                set_control(host, p, x, j, i >= had, page, n in driven)


def _count(host, o, q, want, driven):
    """Brings the number of blocks to `want`, but keeps those at the end that hold something."""
    while q.numBlocks > want:
        last = [p for p in _members(o, q.name) if _index(q.name, p.name) == q.numBlocks - 1]
        if any(p.name in driven or reading.holds_value(host, p) and not reading.rests(host, p) for p in last):
            return
        q.numBlocks -= 1
    if q.numBlocks < want:
        q.numBlocks = want


def _index(sequence, name):
    """Number of the block in which a parameter stands."""
    return int(re.match("[0-9]+", name[len(sequence):])[0])


def _sort(o, rows, pages, made):
    """Brings pages and controls into the order of the list, before those of a person. A page of the program that is empty now goes."""
    wanted = list(dict.fromkeys(map(_page, rows)))
    names = lambda k: [*parts(k), *([p.name for p in _members(o, k["name"])] if k["kind"] == "sequence" else [])]  # noqa: E731
    ours = {n for k in rows for n in names(k)}
    for page in wanted:
        here, mine = [p.name for p in pages[page].pars], [k for k in rows if _page(k) == page]
        if [x for x in here if x in ours] != [x for k in mine for x in names(k)]:
            pages[page].sort(*[k["name"] for k in mine], *[x for x in here if x not in ours])
    for x in list(o.customPages):
        if x.name in made and x.name not in wanted and not x.pars:
            x.destroy()
    now = [x.name for x in o.customPages]
    if [n for n in now if n in wanted] != wanted:
        o.sortCustomPages(*wanted, *[n for n in now if n not in wanted])


def restore(host, p, k, was):
    """Gives a parameter that had to be made again what it held before, if its new kind can hold that."""
    how, value, expr, bound = was
    mode = host.modes()
    if how == mode.EXPRESSION:
        p.expr = expr
        p.mode = how
    elif how == mode.BIND:
        p.bindExpr = bound
        p.mode = how
    else:
        start = p.val
        try:
            p.val = value
        except (TypeError, ValueError):
            p.val = start
        if not survives(host, p, k) or type(value) is not bool and p.val != value and not same_float(value, p.val) and not isinstance(value, str):
            p.val = start


def set_control(host, p, k, i, fresh, page, driven=False):
    """One parameter of a control. The value of one that is `driven` belongs to a field of its own."""
    if p.page.name != page.name:
        p.page = page
    rule = "me.par.%s" % k["enable"] if "enable" in k else ""
    for field, v in (("label", k["label"]), ("help", k.get("help", "")), ("enableExpr", rule), ("startSection", k.get("line", False)), ("readOnly", k.get("locked", False))):
        # The parts of a group share some of these.
        if (getattr(p, field) or type(v)()) != v:
            setattr(p, field, v)
    if "default" not in k or k["kind"] == "sequence":
        return
    start = k["default"][i] if isinstance(k["default"], list) else k["default"]
    # `isDefault` speaks for the whole group, so one moved number would hold the others back.
    rests = p.mode == host.modes().CONSTANT and (p.isDefault or p.val == p.default)
    if "choices" in k:
        p.menuNames, p.menuLabels = k["choices"], k.get("labels", k["choices"])
        rests = rests or k["kind"] == "choice" and p.val not in k["choices"]
    if k["kind"] in ("float", "int") or isinstance(k["default"], list):
        low, high, p.clampMin, p.clampMax = limits(k)
        p.min = p.normMin = low
        p.max = p.normMax = high
    p.default = start
    if (fresh or rests) and not driven:
        p.val = start
