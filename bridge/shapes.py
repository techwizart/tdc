"""What operators of a class look like: parameters, connectors and switches, learned from throw-away ones inside the bridge."""
import math
import re
import socket

from .rules import SWITCHES, SYSTEM, HostError


class Learned:
    """What throw-away operators said about their classes in this session. Kept as `host.learned` and used only here."""

    def __init__(self):
        # By class: the shape, and the switches that really move.
        self.shapes, self.switches = {}, {}


def param_shape(p):
    style = p.style
    kind = "bool" if p.isToggle else "menu" if style == "Menu" else "op" if p.isOP else "string" if p.isString or p.isMenu else None
    if kind is None:
        kind = "int" if p.isInt else "number" if p.isNumber or p.isFloat else "other"
    pulse = p.isPulse or p.isMomentary
    return {"style": "Pulse" if pulse else style, "kind": kind, "menu": list(p.menuNames or []) if kind == "menu" else None, "read_only": bool(p.readOnly)}


def sequences(o):
    return [p.name for p in o.pars("*") if p.style == "Sequence" and not p.isCustom]


def inside(o):
    """What a component contains, to tell the contents that TouchDesigner supplies from work that was added."""
    return [o.numChildrenRecursive] + sorted("%s %s" % (c.name, c.OPType) for c in o.children)


def shape_of(o):
    return {
        "params": {p.name: param_shape(p) for p in o.pars("*")},
        "sequences": sequences(o),
        "family": o.family,
        "max_inputs": o.maxInputs if not o.isCOMP else len(o.inputConnectors),
        "min_inputs": 0 if o.isCOMP else int(o.minInputs),
        "outputs": len(o.outputConnectors),
        "inside": inside(o) if o.isCOMP else None,
        # Connectors at the top and at the bottom, which only 3D objects and panels have.
        "above": len(o.inputCOMPConnectors) if o.isCOMP else 0,
        "below": len(o.outputCOMPConnectors) if o.isCOMP else 0,
        "text": None if not written(o) else "table" if o.isTable else "text",
    }


def written(o):
    """Whether a person writes the content of the operator, and not its inputs or parameters. Then it has a button that opens an editor."""
    return bool(o.isDAT and o.par["edit"] is not None)


def shape(host, scope, name):
    return shape_of(host.child(scope, name))


def switches(host, kind):
    """Switches that really move on operators of this class, tried on a throw-away one."""
    known = host.learned.switches
    if kind not in known:
        known[kind] = sample(host, kind, lambda o: {f for f in SWITCHES if _moves(o, f)})
    return known[kind]


def _moves(o, f):
    good = False
    try:
        old = bool(getattr(o, f))
        setattr(o, f, not old)
        good = bool(getattr(o, f)) != old
        setattr(o, f, old)
    except Exception:  # noqa: BLE001 - an operator without this switch
        pass
    return good


def pen(host):
    """The component inside the bridge for throw-away operators. Nothing cooks there."""
    host.main()
    o = host.bridge.op("probe")
    if o is not None:
        # What stands here was left by a request that never ended, for example because TouchDesigner was closed in the middle.
        clean(o)
    if o is None or not o.valid:
        o = host.bridge.create("baseCOMP", "probe")
    o.allowCooking = False
    return o


def clean(home):
    """Removes everything in the component for throw-away operators. If one of them cannot be destroyed, the component goes with it."""
    left = False
    for x in list(home.ops("*", includeUtility=True)):
        try:
            if x.valid and x.parent().path == home.path:
                x.destroy()
        except Exception:  # noqa: BLE001 - the others have to go all the same
            left = True
    if left and home.valid:
        home.destroy()


def _type_of(host, kind):
    """The class of built-in operators with this name, if TouchDesigner has it. It says what holds for every one of them, and none has to be made for that."""
    t = getattr(host.td, kind, None)
    return t if isinstance(t, type) and getattr(t, "OPType", None) == kind else None


def _turned(host, home, t, name):
    """An operator of a class that TouchDesigner has and does not list, and the names of the parameters that keep the values of what it was before.
    Observed in build 2025.33230: `create` refuses such a class, and an operator of the same family can become one."""
    o = home.create("null" + t.family, name, initialize=False)
    before = {p.name for p in o.pars("*")}
    return o.changeType(t), before


def sample(host, kind, look, name="probe1", initialize=True, unlisted=False):
    """What `look` says about a throw-away operator inside the bridge, never inside the project. With `unlisted` also of a class that nobody can create directly, and
    then `look` gets the names of the parameters whose values say nothing about the class."""
    t = _type_of(host, kind)
    if t is not None and not getattr(t, "supported", True):
        raise HostError("this TouchDesigner says that it does not support a %s here" % kind)
    listed = t is None or any(x.__name__ == kind for x in host.td.families.get(t.family, ()))
    home = pen(host)
    try:
        seen = look
        try:
            o = home.create(kind, name, initialize=initialize)
        except Exception:  # noqa: BLE001 - only then it is known that nobody can make one
            if listed or not unlisted:
                raise
            o, before = _turned(host, home, t, name)
            seen = lambda o: look(o, before)  # noqa: E731
        if o is None or o.OPType != kind or not o.supported:
            raise HostError("this TouchDesigner cannot create a %s" % kind)
        return seen(o)
    except HostError:
        raise
    except Exception as e:
        raise HostError("this TouchDesigner cannot create a %s: %s" % (kind, e)) from None
    finally:
        clean(home)


def probe(host, kind):
    """Shape of a class."""
    known = host.learned.shapes
    if kind not in known:
        known[kind] = sample(host, kind, shape_of)
    return known[kind]


def classes(host, limit):
    """Names of all operator classes by family, the custom ones that the project uses, and how many wires each built-in class takes. What stands in a component decides
    about its connectors. Makes no operator."""
    host.main()
    families = {f: sorted(getattr(t, "__name__", str(t)) for t in types) for f, types in host.td.families.items()}
    stack, seen, used = list(host.td.op("/").children), 0, set()
    while stack and seen < limit:
        o = stack.pop()
        seen += 1
        if o.isCOMP:
            if o.path in SYSTEM:
                continue
            stack.extend(o.children)
        elif o.isCustom:
            used.add(o.OPType)
    own = [t for t in map(lambda n: _type_of(host, n), dir(host.td)) if t is not None and t.family != "COMP" and not t.isCustom]
    return {"families": families, "custom_in_use": sorted(used), "inputs": {t.OPType: [t.minInputs, t.maxInputs] for t in own}}


def _type(p):
    """The type of a parameter in a catalog."""
    style = str(p.style)
    if p.isToggle:
        return "ParToggle"
    if p.isPulse or p.isMomentary:
        return "ParPulse" if p.isPulse else "ParMomentary"
    if p.isOP:
        return "Par" + style if style in ("CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP") else "ParOP"
    if p.isMenu:
        return "ParMenu" if style == "Menu" else "ParStrMenu"
    if p.isNumber or p.isFloat or p.isInt:
        return "ParInt" if p.isInt else "ParFloat"
    if p.isString:
        return "Par" + style if style in ("File", "FileSave", "Folder") else "ParStr"
    return "ParPython"


def declare(p):
    """A parameter as a catalog describes it."""
    plain = lambda x: x if isinstance(x, (bool, int, str)) or isinstance(x, float) and math.isfinite(x) else None  # noqa: E731
    v = {"type": _type(p), "label": str(p.label), "page": str(getattr(p.page, "name", p.page) or ""), "style": str(p.style)}
    if p.isMenu:
        v["menu"] = [str(n) for n in p.menuNames or []]
    v["default"] = plain(p.default)
    if v["type"] in ("ParInt", "ParFloat"):
        v["range"] = [plain(p.min) if p.clampMin else None, plain(p.max) if p.clampMax else None]
    return v


def describe(host, kind):
    def look(o):
        return {
            "label": str(o.label), "family": o.family, "custom": bool(o.isCustom), "min_inputs": o.minInputs, "max_inputs": o.maxInputs,
            "outputs": len(o.outputConnectors), "params": {p.name: declare(p) for p in o.pars("*") if p.style != "Header"},
        }  # fmt: skip

    return sample(host, kind, look)


def detail(host, kind):
    """Everything that a catalog can hold about a class, from two throw-away operators, one after the other. `varies` names what they do not agree
    about, and what each of them says is no fact about the class. Their start scripts do not run."""
    first, second = [sample(host, kind, lambda o, before=None: _whole(host, o, before), n, initialize=False, unlisted=True) for n in ("probe1", "probe2")]
    first["varies"] = _differ(first, second, ("params",))
    for n, v in first["params"].items():
        w = second["params"].get(n)
        v["varies"] = ["parameter"] if w is None else sorted({*v["varies"], *w["varies"], *_differ(v, w, ("varies",))})
    return first


def _ask(p, name, otherwise):
    """What a parameter says, where not every kind of parameter or every build has an answer."""
    try:
        return getattr(p, name)
    except Exception:  # noqa: BLE001 - then nobody knows it, which is an answer too
        return otherwise


def _differ(a, b, apart):
    return sorted(k for k in {*a, *b} if k not in apart and a.get(k) != b.get(k))


def _whole(host, o, before):
    groups = {}
    for p in o.pars("*"):
        g = _ask(p, "parGroup", None)
        if g is not None and len(g) > 1 and not p.isCustom:
            groups[str(g.name)] = [x.name for x in g]
    return {
        "label": str(o.label), "family": o.family, "custom": bool(o.isCustom), "min_inputs": o.minInputs, "max_inputs": o.maxInputs,
        "outputs": len(o.outputConnectors), "groups": groups,
        "text": None if not written(o) else "table" if o.isTable else "text", "refused": before is not None,
        "hangs": bool(o.isCOMP and o.inputCOMPConnectors and o.outputCOMPConnectors),
        "params": {p.name: _closely(host, p, p.name in (before or ())) for p in o.pars("*") if p.style != "Header" and not p.isCustom},
    }  # fmt: skip


def _closely(host, p, kept):
    """A parameter as `declare` describes it, with everything else that belongs to its class. `kept`: its value comes from another operator."""
    v, varies = declare(p), set()
    series = _ask(p, "sequence", None)
    v.update(read_only=bool(p.readOnly), hidden=bool(_ask(p, "hidden", False)), sequence=None if series is None else str(series.name))
    if p.isMenu:
        v["menu_labels"] = [str(n) for n in p.menuLabels or []]
        if _ask(p, "menuSource", None):
            varies.add("menu")
    if p.style == "Sequence":
        v.update(type="ParSequence", range=[None, _ask(series, "maxBlocks", None)])
    elif p.isOP and re.fullmatch("[A-Za-z]+", v["style"]):
        v["type"] = "Par" + v["style"]
    if kept or not _constant(host, p) or _elsewhere(host, v["default"]):
        varies.add("default")
    v["varies"] = sorted(varies)
    return v


def _constant(host, p):
    """Whether a new operator simply holds the default, and no expression decides about it."""
    constant = host.modes().CONSTANT
    if p.mode != constant or _ask(p, "defaultMode", constant) != constant:
        return False
    if p.isOP or p.isPulse or p.isMomentary:
        return True
    a, b = p.val, p.default
    return a == b or isinstance(a, float) and isinstance(b, (int, float)) and math.isclose(a, b, rel_tol=1e-6)


def _elsewhere(host, text):
    """Whether a text names this project or this computer."""
    if not isinstance(text, str):
        return False
    names = (str(host.td.project.name), str(host.td.project.folder), socket.gethostname())
    return any(len(n) > 2 and n.lower() in text.lower() for n in names)
