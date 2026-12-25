"""What operators of a class look like: parameters, connectors and switches, learned from throw-away ones inside the bridge."""
import math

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
    }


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
    o = host.bridge.op("probe") or host.bridge.create("baseCOMP", "probe")
    o.allowCooking = False
    return o


def clean(home):
    for x in list(home.children):
        if x.valid:
            x.destroy()


def sample(host, kind, look):
    """What `look` says about a throw-away operator inside the bridge, never inside the project."""
    home = pen(host)
    try:
        o = home.create(kind, "probe1")
        if o is None or o.OPType != kind or not o.supported:
            raise HostError("this TouchDesigner cannot create a %s" % kind)
        return look(o)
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
    """Names of all operator classes by family, and the custom ones that the project uses."""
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
    return {"families": families, "custom_in_use": sorted(used)}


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
