"""The controls of a component: compares its custom parameters with the list of the program and brings them there."""
from . import reading
from .rules import KEY, ROOT, HostError, approval, controls, fate, first_users, limits, parts, reads, same_float, style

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
    known = (host.record(o) or {}).get("controls") or {}
    want = {n: k for k in rows for n in parts(k)}
    have = {p.name: p for p in o.customPars}
    out = {}
    for n in dict.fromkeys([*have, *want]):
        out[n] = {"exists": n in have, "origin": _origin(known, n, name == ROOT), "wanted": n in want, **_compared(host, o, have.get(n), want.get(n)),
                  "used": first_users(users, n)}  # fmt: skip
    # A control with several numbers is one thing: some of its parts alone cannot be taken over.
    for k in rows:
        group = [out[n] for n in parts(k)]
        foreign = [f for f in group if f["exists"] and f["origin"] != "program"]
        if foreign and not all(f["exists"] and f["fits"] for f in group):
            for f in foreign:
                f["fits"] = False
    return out


def _origin(known, n, root):
    """Who made the parameter `n`, by the record of the controls."""
    if n not in known.get("names", []):
        return "person"
    taken = known.get("adopted")
    # Earlier versions took parameters of the root over without a note, so there nobody knows who made one.
    return "adopted" if n in (taken or {}) or taken is None and root else "program"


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


def control_needs(host, scope, name, logical, text, users):
    """(reason why the list is impossible or None, approvals that it needs)."""
    needs = []
    for n, f in ownership(host, scope, name, text, users).items():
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
    known = host.record(o).get("controls") or {}
    rows = controls(text) if text is not None else []
    facts = control_facts(host, o, name, rows, {})
    fates = {n: fate(f)[0] for n, f in facts.items()}
    bad = [n for n, x in fates.items() if x == "refuse"]
    if bad:
        raise HostError(refusal(o.path, bad[0], facts[bad[0]]))
    adopted = _hand_over(o, known, fates, name == ROOT)
    saved = {p.name: (p.mode, p.val, p.expr, p.bindExpr) for p in o.customPars if fates[p.name] == "remake" and not reading.rests(host, p)}
    for n in [n for n, x in fates.items() if x in ("remove", "remake")]:
        p = _have(o).get(n)
        # The parts of a group go together, so one may be gone already.
        if p is not None:
            p.destroy()
    pages = {x.name: x for x in o.customPages}
    made = [n for n in known.get("pages", [PAGE]) if n in pages]
    for n in dict.fromkeys(map(_page, rows)):
        if n not in pages:
            pages[n] = o.appendCustomPage(n)
            made.append(n)
    for k in rows:
        _put(host, o, k, pages[_page(k)], fates, saved)
    _sort(o, rows, pages, made)
    r = host.record(o)
    r.pop("controls", None)
    if rows:
        names, there = [n for k in rows for n in parts(k)], {x.name for x in o.customPages}
        r["controls"] = {"text": text, "names": names, "pages": [n for n in made if n in there], "adopted": adopted, "seen": reading.controls_now(o, names)}
    o.store(KEY, r)


def _have(o):
    return {p.name: p for p in o.customPars}


def _page(k):
    return k.get("page", PAGE)


def _hand_over(o, known, fates, root):
    """Gives parameters back to the person, and notes how those look that the program takes over. Returns the notes of all that it has now."""
    adopted = dict(known.get("adopted") or {})
    # Earlier versions took parameters of the root over without a note.
    unnoted = known.get("names", []) if root and "adopted" not in known else []
    for n, p in _have(o).items():
        if fates[n] == "release":
            give_back(o, p, adopted.pop(n, None) or look_of(p))
        elif fates[n] == "adopt" or n in unnoted:
            adopted[n] = look_of(p)
    return adopted


def _put(host, o, k, page, fates, saved):
    """Makes one control if it is missing, and sets all its parameters."""
    fresh = any(n not in _have(o) for n in parts(k))
    if fresh:
        getattr(page, "append" + style(k))(k["name"], label=k["label"])
    now = _have(o)
    for i, n in enumerate(parts(k)):
        p = now.get(n)
        if p is None or reads(p.style) != reads(style(k)):
            raise HostError("TouchDesigner did not make the parameter %s as %s%s" % (n, style(k), "" if p is None else ", but as " + p.style))
        set_control(host, p, k, i, fresh or fates[n] == "reset", page)
        if n in saved:
            restore(host, p, k, saved[n])


def _sort(o, rows, pages, made):
    """Brings pages and controls into the order of the list, before those of a person. A page of the program that is empty now goes."""
    wanted, ours = list(dict.fromkeys(map(_page, rows))), {n for k in rows for n in parts(k)}
    for page in wanted:
        here, mine = [p.name for p in pages[page].pars], [k for k in rows if _page(k) == page]
        if [x for x in here if x in ours] != [x for k in mine for x in parts(k)]:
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


def set_control(host, p, k, i, fresh, page):
    """One parameter of a control."""
    if p.page.name != page.name:
        p.page = page
    rule = "me.par.%s" % k["enable"] if "enable" in k else ""
    for field, v in (("label", k["label"]), ("help", k.get("help", "")), ("enableExpr", rule), ("startSection", k.get("line", False)), ("readOnly", k.get("locked", False))):
        # The parts of a group share some of these.
        if (getattr(p, field) or type(v)()) != v:
            setattr(p, field, v)
    if "default" not in k:
        return
    start = k["default"][i] if isinstance(k["default"], list) else k["default"]
    # `isDefault` speaks for the whole group, so one moved number would hold the others back.
    rests = p.mode == host.modes().CONSTANT and (p.isDefault or p.val == p.default)
    if "choices" in k:
        p.menuNames = p.menuLabels = k["choices"]
        rests = rests or k["kind"] == "choice" and p.val not in k["choices"]
    if k["kind"] in ("float", "int") or isinstance(k["default"], list):
        low, high, p.clampMin, p.clampMax = limits(k)
        p.min = p.normMin = low
        p.max = p.normMax = high
    p.default = start
    if fresh or rests:
        p.val = start
