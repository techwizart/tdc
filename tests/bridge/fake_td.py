"""A small deterministic stand-in for the `td` module. It follows the documented API of build 2025.33550 where
the bridge uses it, and enforces the rule that objects belong to the main thread. It is not evidence about TouchDesigner."""
import enum
import fnmatch
import json
import os
import re
import struct
import sys
import threading
import types

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
CLASSES = json.load(open(os.path.join(ROOT, "schemas", "td-2025.33550-windows.json"), encoding="utf-8"))["classes"]
# A plugin that no catalog knows.
CLASSES["beatfinderCHOP"] = {"family": "CHOP", "custom": True, "params": {
    "Method": {"type": "ParMenu", "style": "Menu", "page": "Beat", "menu": {"values": ["energy", "flux"]}},
    "Threshold": {"type": "ParFloat", "style": "Float", "page": "Beat"}, "Source": {"type": "ParCHOP", "style": "CHOP", "page": "Beat"},
    "Reset": {"type": "ParPulse", "style": "Pulse", "page": "Beat"}, "Hold": {"type": "ParToggle", "style": "Toggle", "page": "Beat"},
}}  # fmt: skip
# Classes with a connector at the top and one at the bottom, as the help describes them, by the class that they are made of.
ABOVE = ("ObjectCOMP", "PanelCOMP")
MAIN = threading.get_ident()
VIOLATIONS = []
# Inputs and defaults that the catalog leaves unknown. Invented for the tests.
INPUTS = {"constantCHOP": 1, "nullCHOP": 1, "mathCHOP": 9999, "mergeCHOP": 9999, "crossTOP": 2, "constantTOP": 0, "crossCHOP": 9999, "compositeTOP": 9999, "switchTOP": 9999}
DEFAULTS = {("mathCHOP", "gain"): 1.0, ("levelTOP", "brightness1"): 1.0, ("constantCHOP", "const0name"): "chan1"}
SINGLE = set()  # parameters that a test stores in single precision
ids = iter(range(100, 10**9))


# Classes that TouchDesigner has and does not list. Observed in build 2025.33230: `create` refuses them, and another operator can become one.
UNLISTED = {"pitchCHOP", "svgTOP", "webDAT"}


def wires(kind):
    """Smallest and largest number of inputs."""
    least = {"feedbackTOP": 1, "blurTOP": 1, "crossTOP": 2}.get(kind, 0)
    return least, 9999 if kind.startswith(("merge", "composite")) else INPUTS.get(kind, 0 if CLASSES[kind]["family"] == "COMP" else 2)


def touch():
    if threading.get_ident() != MAIN:
        VIOLATIONS.append(threading.current_thread().name)
        raise RuntimeError("TouchDesigner object used outside the main thread")


def plain(v):
    """TouchDesigner saves storage with the project and reads it before the bridge runs, so a class of the bridge must never get into it."""
    if type(v) not in (dict, list, tuple, str, int, float, bool, type(None)):
        raise TypeError("%s is not a plain value" % type(v).__name__)
    for x in [*v, *v.values()] if isinstance(v, dict) else v if isinstance(v, (list, tuple)) else ():
        plain(x)


class ParMode(enum.Enum):
    CONSTANT, EXPRESSION, EXPORT, BIND = range(4)


class Par:
    def __init__(self, owner, name, info):
        d = self.__dict__
        kind, style = info["type"], info.get("style")
        if kind == "Par" and info.get("help_style") in ("Float", "XYZ", "anglejack"):
            # The declarations name no type for it, the help a number. Build 2025.33230 takes 45.0 for the angle of a Transform TOP.
            kind, style = "ParFloat", "Float"
        d.update(owner=owner, name=name, style=style, readOnly=False, isCustom=False)
        d["isToggle"], d["isMenu"] = kind == "ParToggle", kind in ("ParMenu", "ParStrMenu")
        d["isPulse"], d["isMomentary"] = kind == "ParPulse", kind == "ParMomentary"
        d["isInt"] = kind in ("ParInt", "ParSequence")
        d["isFloat"] = kind in ("ParFloat", "ParXYZW", "ParRGBA", "ParUVW", "ParWH", "ParLRBT")
        d["isNumber"] = d["isInt"] or d["isFloat"]
        d["isOP"] = kind[3:] in ("OP", "CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP", "TOPMulti")
        d["isString"] = kind in ("ParStr", "ParFile", "ParFileSave", "ParFolder", "ParStrMenu", "Par")
        menu = (info.get("menu") or {}).get("values") or []
        d["menuNames"] = menu if d["isMenu"] else None
        zero = False if d["isToggle"] or d["isPulse"] or d["isMomentary"] else 0 if d["isInt"] else 0.0 if d["isFloat"] else menu[0] if kind == "ParMenu" and menu else ""
        d["default"] = DEFAULTS.get((owner.OPType, name), zero)
        d.update(label=name.capitalize(), page=types.SimpleNamespace(name=info.get("page", "")), min=0.0, max=1.0, clampMin=True, clampMax=False)
        d.update(normMin=0.0, normMax=1.0, menuLabels=None, help="", enableExpr="", startSection=False)
        d.update(hidden=False, menuSource="", defaultExpr="", defaultMode=ParMode.CONSTANT)
        d.update(_val=d["default"], _expr="", _bind="", _mode=ParMode.CONSTANT, exportOP=None, exportSource=None)

    def __getattribute__(self, k):
        if k in ("val", "expr", "bindExpr", "mode", "isDefault"):
            touch()
            d = object.__getattribute__(self, "__dict__")
            if k == "isDefault":
                # As observed: one moved number of a group speaks for all of them.
                group = [p.__dict__ for p in d["owner"]._pars.values() if p.style == d["style"] and p.name[:-1] == d["name"][:-1]] if d["style"] in Page.GROUPS else [d]
                return all(x["_mode"] == ParMode.CONSTANT and x["_val"] == x["default"] for x in group)
            return d[{"val": "_val", "expr": "_expr", "bindExpr": "_bind", "mode": "_mode"}[k]]
        return object.__getattribute__(self, k)

    def __setattr__(self, k, v):
        touch()
        d = self.__dict__
        if k == "val" and self.style == "Sequence":
            return
        if k == "val":
            if self.isOP and isinstance(v, OP):
                v = v.name
            if self.isToggle:
                v = bool(v)
            elif self.isFloat:
                v = float(v)
                if (self.owner.OPType, self.name) in SINGLE:
                    v = struct.unpack("f", struct.pack("f", v))[0]
            elif self.isInt:
                v = int(v)
            elif self.menuNames and v not in self.menuNames and self.style == "Menu":
                raise ValueError("not in the menu")
            hook = td.hooks.get("normalize")
            d["_val"], d["_mode"] = (hook(self, v) if hook else v), ParMode.CONSTANT
        elif k == "expr":
            d["_expr"], d["_mode"] = v, ParMode.EXPRESSION
        elif k == "bindExpr":
            d["_bind"] = v
        elif k == "mode":
            d["_mode"] = v
        elif k == "page" and self.isCustom:
            assert isinstance(v, Page) and v.owner is self.owner
            d.update(page=v, _page=v)
            # Shows at the end of its new page.
            self.owner.customPars.append(self.owner.customPars.pop(self.owner.customPars.index(self)))
        elif k in ("help", "enableExpr", "startSection", "readOnly") and self.isCustom:
            d[k] = v
        elif k in ("default", "label", "min", "max", "normMin", "normMax", "clampMin", "clampMax", "menuNames", "menuLabels") and (self.isCustom or k == "default"):
            d[k] = list(v) if k.startswith("menu") else v
        else:
            raise AttributeError(k)
        self.owner._changed()

    def eval(self):
        # The settings of the bridge itself are the only parameters it may evaluate.
        assert self.isCustom and self.owner.name == "tdl_bridge", "the bridge must not evaluate parameters"
        return self._val

    @property
    def valid(self):
        return self.owner._pars.get(self.name) is self

    @property
    def parGroup(self):
        """The parameters of one line."""
        groups = CLASSES[self.owner.OPType].get("groups") or {}
        name, names = next((g for g in groups.items() if self.name in g[1]), (self.name, [self.name]))
        return ParGroup(name, [self.owner._pars[n] for n in names if n in self.owner._pars])

    @property
    def sequence(self):
        return next((s for n, s in vars(self.owner.seq).items() if re.match(re.escape(n) + "[0-9]", self.name) or n == self.name), None)

    def destroy(self):
        touch()
        # The parts of a color go together.
        if self.style == "Sequence":
            delattr(self.owner.seq, self.name)
        for p in [p for p in self.owner.customPars if p is self or self.style in Page.GROUPS and p.style == self.style and p.name[:-1] == self.name[:-1]]:
            self.owner.customPars.remove(p)
            del self.owner._pars[p.name]

    def pulse(self, *a, **k):
        assert self.isPulse and td.hooks.get("pulse"), "the bridge must not send pulses"
        td.hooks["pulse"](self)

    def reset(self):
        touch()
        self.__dict__.update(_val=self.default, _expr=self.defaultExpr, _bind="", _mode=self.defaultMode)
        self.owner._changed()
        return True


class ParGroup(tuple):
    def __new__(cls, name, pars):
        g = super().__new__(cls, pars)
        g.name = name
        return g


class Sequence:
    """As observed in build 2025.33230: only `numBlocks` changes the number of blocks. Setting the parameter does nothing."""

    maxBlocks = None

    def __init__(self, owner, name):
        self.owner, self.name, self._n = owner, name, 1

    @property
    def numBlocks(self):
        return self._n

    @numBlocks.setter
    def numBlocks(self, n):
        touch()
        o, first = self.owner, CLASSES[self.owner.OPType]["params"]
        rows = [(k[len(self.name) + 1:], v) for k, v in first.items() if k.startswith(self.name + "0")]
        for i in range(self._n, n):
            for k, v in rows:
                o._pars["%s%d%s" % (self.name, i, k)] = Par(o, "%s%d%s" % (self.name, i, k), v)
        for i in range(n, self._n):
            for k, _ in rows:
                del o._pars["%s%d%s" % (self.name, i, k)]
        self._n = n
        o._changed()


class CustomSequence:
    """As the help describes it: `blockSize` takes the groups after the header into the first block, and its parameters get the names of the block."""

    maxBlocks = None

    def __init__(self, owner, name):
        self.owner, self.name, self._n = owner, name, 0

    def _block(self, i):
        return [p for p in self.owner.customPars if re.match("%s%d[a-z]" % (self.name, i), p.name)]

    @property
    def blockSize(self):
        return len({p.name[:-1] if p.style in Page.GROUPS else p.name for p in self._block(0)})

    @blockSize.setter
    def blockSize(self, n):
        touch()
        assert self._n == 0 and n > 0
        o, taken = self.owner, []
        page = o._pars[self.name].__dict__["_page"]
        after = page.pars[page.pars.index(o._pars[self.name]) + 1:]
        for p in after:
            key = p.name[:-1] if p.style in Page.GROUPS else p.name
            if key not in taken:
                taken.append(key)
            if len(taken) > n:
                break
            del o._pars[p.name]
            p.__dict__["name"] = "%s0%s" % (self.name, p.name.lower())
            o._pars[p.name] = p
        self._n = 1
        o._changed()

    @property
    def numBlocks(self):
        return self._n

    @numBlocks.setter
    def numBlocks(self, n):
        touch()
        assert self._n > 0 and n > 0
        o, first = self.owner, self._block(0)
        for i in range(self._n, n):
            at = o.customPars.index(self._block(i - 1)[-1])
            for j, p in enumerate(first):
                x = Par.__new__(Par)
                x.__dict__.update(p.__dict__, name="%s%d%s" % (self.name, i, p.name[len(self.name) + 1:]), _val=p.default, _expr="", _bind="", _mode=ParMode.CONSTANT)
                o._pars[x.name] = x
                o.customPars.insert(at + 1 + j, x)
        for i in range(n, self._n):
            for p in self._block(i):
                o.customPars.remove(p)
                del o._pars[p.name]
        self._n = n
        o._changed()


class Pars:
    def __init__(self, owner):
        self.__dict__["_o"] = owner

    def __getitem__(self, k):
        return self._o._pars.get(k)

    def __getattr__(self, k):
        p = self._o._pars.get(k)
        if p is None:
            raise AttributeError(k)
        return p

    def __setattr__(self, k, v):
        getattr(self, k).val = v


class Connector:
    def __init__(self, owner, index, is_input):
        self.owner, self.index, self.isInput = owner, index, is_input
        edge = owner._edge("in" if is_input else "out") if owner.isCOMP and owner.OPType != "" else []
        behind = edge[index] if index < len(edge) else None
        self.inOP, self.outOP = (behind, None) if is_input else (None, behind)

    @property
    def connections(self):
        touch()
        if self.isInput:
            row = self.owner._row()
            w = row[self.index] if self.index < len(row) else None
            return [] if w is None else [Connector(w[0], w[1], False)]
        return [Connector(o, i, True) for o in td.everything() for i, w in enumerate(o._row()) if w and w[0] is self.owner and w[1] == self.index]

    def connect(self, target):
        touch()
        if td.hooks.get("connect"):
            td.hooks["connect"](self, target)
        assert self.isInput and target.owner.parent() is self.owner.parent()
        # A wire stays with the operator behind a connector of a component, also when the order changes.
        end = (target.owner, target.owner._edge("out")[target.index] if target.owner.isCOMP else target.index)
        if self.owner.isCOMP:
            self.owner._edge("in")[self.index]._outer = end
            return
        w = self.owner._wires
        w.extend([None] * (self.index + 1 - len(w)))
        w[self.index] = end
        self.owner._trim()

    def disconnect(self):
        touch()
        if self.owner.isCOMP:
            self.owner._edge("in")[self.index]._outer = None
        elif self.index < len(self.owner._wires):
            self.owner._wires[self.index] = None
            if self.owner.closes_gaps:
                self.owner._wires[:] = [w for w in self.owner._wires if w]
            self.owner._trim()


class Hanger:
    """The connector at the top or at the bottom of a component."""

    def __init__(self, owner, is_input):
        self.owner, self.index, self.isInput, self.inOP, self.outOP = owner, 0, is_input, None, None

    @property
    def connections(self):
        touch()
        if self.isInput:
            return [] if self.owner._above is None else [Hanger(self.owner._above, False)]
        return [Hanger(o, True) for o in td.everything() if o._above is self.owner]

    def connect(self, target):
        touch()
        assert self.isInput and not target.isInput and target.owner.parent() is self.owner.parent()
        assert self.owner._kind() == target.owner._kind()
        up = target.owner
        while up is not None:
            if up is self.owner:
                raise td.tdError("a component cannot stand under itself")
            up = up._above
        self.owner._above = target.owner

    def disconnect(self):
        touch()
        self.owner._above = None


class Page:
    def __init__(self, owner, name):
        self.owner, self.name = owner, name

    def _add(self, key, kind, style, label):
        if not re.fullmatch("[A-Z][a-z0-9]*", key):
            raise td.tdError("invalid name of a custom parameter")
        # As observed: a group of two or three numbers has the style of the largest one.
        shown = {"XY": "XYZW", "XYZ": "XYZW", "UV": "UVW", "RGB": "RGBA"}.get(style, style)
        p = Par(self.owner, key, {"type": kind, "style": shown, "page": self.name})
        p.__dict__.update(isCustom=True, label=label or key, _page=self, page=self)
        self.owner._pars[key] = p
        self.owner.customPars.append(p)

    def _maker(kind, style):  # noqa: N805
        return lambda self, key, label=None, order=None, replace=True: self._add(key, kind, style, label)

    appendToggle, appendInt, appendStr = _maker("ParToggle", "Toggle"), _maker("ParInt", "Int"), _maker("ParStr", "Str")
    appendFloat, appendMenu = _maker("ParFloat", "Float"), _maker("ParMenu", "Menu")

    appendPulse, appendMomentary, appendHeader = _maker("ParPulse", "Pulse"), _maker("ParMomentary", "Momentary"), _maker("ParHeader", "Header")
    appendStrMenu, appendFile = _maker("ParStrMenu", "StrMenu"), _maker("ParFile", "File")
    appendFileSave, appendFolder = _maker("ParFileSave", "FileSave"), _maker("ParFolder", "Folder")
    for _k in ("OP", "CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP", "TOPMulti"):
        locals()["append" + _k] = _maker("Par" + _k, _k)
    appendPython = _maker("ParPython", "Python")

    def appendSequence(self, key, label=None, order=None, replace=True):
        self._add(key, "ParSequence", "Sequence", label)
        setattr(self.owner.seq, key, CustomSequence(self.owner, key))

    GROUPS = ("RGB", "RGBA", "XY", "XYZ", "XYZW", "UV", "UVW", "WH")

    def _group(style):  # noqa: N805
        return lambda self, key, label=None, order=None, replace=True: [self._add(key + c.lower(), "ParFloat", style, label) for c in style] and None

    for _k in GROUPS:
        locals()["append" + _k] = _group(_k)

    @property
    def pars(self):
        return [p for p in self.owner.customPars if p.__dict__["_page"] is self]

    def sort(self, *names):
        def at(p):
            # The blocks of a sequence follow it.
            own = [s for s in vars(self.owner.seq) if re.match(s + "[0-9]+[a-z]", p.name)] if p.isCustom else []
            return next(i for i, n in enumerate(names) if n in own or p.name == n or p.style in self.GROUPS and p.name[:-1] == n)

        order = sorted(self.pars, key=at)
        self.owner.customPars[:] = [p for p in self.owner.customPars if p not in order] + order

    def destroy(self):
        [p.destroy() for p in self.pars if p.valid]
        self.owner.customPages.remove(self)


class OP:
    def __init__(self, kind, name, parent):
        if kind not in CLASSES:
            raise td.tdError("unknown operator type")
        c = CLASSES[kind]
        self.id, self._name, self._parent, self.OPType, self.family = next(ids), name, parent, kind, c["family"]
        self._valid, self._kids, self._wires, self.storage, self._tags = True, [], [], {}, set()
        # Operators in this one by name, as far as they were counted. A new name or a removal starts it again.
        self._names, self._counted = {}, 0
        self.nodeX, self.nodeY, self.comment, self.color = 0, 0, "", (0.5, 0.5, 0.5)
        self._outer = None
        self.isCustom, self.label, (self.minInputs, self.maxInputs) = bool(c.get("custom")), kind, wires(kind)
        self.nodeWidth, self.nodeHeight, self.utility = 130, 90, False
        # As the help describes them: which operators have which flag, and that only components can stop cooking.
        self._flags = dict.fromkeys(("render", "display", "viewer", "bypass", "lock", "activeViewer", "cloneImmune"), False)
        if self.family in ("CHOP", "DAT"):
            self._flags["export"] = False
        self._flags["allowCooking"], self._kept, self.isPrivate = True, None, False
        self.replicator, self.docked, self.customPars = None, [], []
        self.customPages = []
        self.supported, self.totalCooks, self.cookAbsFrame, self.cpuCookTime = True, 0, 0, 0.0
        self._above = None
        # A new one of these has a text to begin with.
        self._text = "# me - this DAT\n" if "execute" in kind else ""
        for f in ("CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT"):
            setattr(self, "is" + f, self.family == f)
        self._pars = {}
        for n, info in c["params"].items():
            self._pars[n] = Par(self, n, info)
        self.par = Pars(self)
        self.seq = types.SimpleNamespace(**{n: Sequence(self, n) for n, i in c["params"].items() if i.get("style") == "Sequence"})
        self.dock = None

    def _flag(name):  # noqa: N805
        def write(self, v):
            touch()
            hook = td.hooks.get("flag")
            if hook:
                hook(self, name, v)
            thing = "material" in self._pars or self.OPType in ("cameraCOMP", "lightCOMP")
            has = {"export": name in self._flags, "render": self.isSOP or self.isPOP or thing, "display": self.family in ("CHOP", "TOP", "SOP", "POP") or thing}
            if not has.get(name, True):
                raise td.tdError("%s has no %s flag" % (self.OPType, name))
            if name == "allowCooking" and not self.isCOMP and not v:
                raise td.tdError("only components can disable cooking")
            # A locked operator keeps the data of this moment.
            if name == "lock":
                self._kept = self._value() if v and self._valid and not self.isCOMP else None
            self._flags[name] = bool(v)
            if name == "export":
                self._export()

        return property(lambda self: self._flags[name], write)

    render, display, viewer = _flag("render"), _flag("display"), _flag("viewer")
    bypass, lock, allowCooking, activeViewer, cloneImmune = _flag("bypass"), _flag("lock"), _flag("allowCooking"), _flag("activeViewer"), _flag("cloneImmune")
    export = _flag("export")

    def _export(self):
        """As the help describes the method by name: each channel called `path:parameter` drives that parameter, found from the parent."""
        for p in [p for o in td.everything() for p in o._pars.values() if p.__dict__["exportOP"] is self]:
            p.__dict__.update(exportOP=None, exportSource=None, _mode=ParMode.CONSTANT if p.__dict__["_mode"] == ParMode.EXPORT else p.__dict__["_mode"])
        if not self._valid or not self._flags.get("export") or not self.isCHOP or self._pars["exportmethod"].__dict__["_val"] != "autoname":
            return
        for i, name in enumerate(str(self._pars["renameto"].__dict__["_val"]).split() if "renameto" in self._pars else []):
            path, _, par = name.rpartition(":")
            o = self._parent.op(path) if path else None
            if o is not None and par in o._pars:
                o._pars[par].__dict__.update(exportOP=self, exportSource=types.SimpleNamespace(index=i, name=name), _mode=ParMode.EXPORT)

    def _kind(self):
        """Whether it is a 3D object or a panel, or None."""
        k = self.OPType
        while k in CLASSES and k not in ABOVE:
            k = CLASSES[k].get("parent")
        return k if k in ABOVE else None

    @property
    def inputCOMPConnectors(self):
        return [Hanger(self, True)] if self._kind() else []

    @property
    def outputCOMPConnectors(self):
        return [Hanger(self, False)] if self._kind() else []

    isTable = property(lambda self: self.OPType == "tableDAT")
    numRows = property(lambda self: len(self.rows(val=True)))
    numCols = property(lambda self: max(map(len, self.rows(val=True)), default=0))

    def rows(self, *names, val=False):
        assert val and not names
        return [r.split("\t") for r in self._text.split("\n")[:-1]]

    def clear(self):
        self._text = ""

    def appendRow(self, vals):
        assert self.isTable
        self._text += "\t".join(vals) + "\n"

    @property
    def closes_gaps(self):
        """Observed in build 2025.33230: these operators hold no gaps, and `setInputs` does not shorten their list."""
        return self.OPType.startswith(("merge", "composite"))

    def sortCustomPages(self, *names):
        assert sorted(names) == sorted(p.name for p in self.customPages)
        self.customPages.sort(key=lambda p: names.index(p.name))

    def appendCustomPage(self, name):
        page = Page(self, name)
        self.customPages.append(page)
        return page

    def __getattribute__(self, k):
        if k not in ("_valid", "__class__", "__dict__"):
            touch()
        return object.__getattribute__(self, k)

    @property
    def valid(self):
        return self._valid

    @property
    def name(self):
        return self._name

    @name.setter
    def name(self, v):
        old, up = self._name, self._parent
        if v == old and up._find(v) is self:
            return
        while any(o is not self and o._name == v for o in up._kids):
            v = re.sub(r"\d*$", lambda m: str(int(m[0] or 0) + 1), v, count=1)
        self._name = v
        up._names, up._counted = {}, 0
        if td.follow_renames and v != old:
            for o in self._parent._kids:
                for p in o._pars.values():
                    d = p.__dict__
                    if p.isOP and isinstance(d["_val"], str) and old in d["_val"].split():
                        d["_val"] = " ".join(v if w == old else w for w in d["_val"].split())
                    d["_expr"] = d["_expr"].replace("op('%s')" % old, "op('%s')" % v)
                    d["_bind"] = d["_bind"].replace("op('%s')" % old, "op('%s')" % v)

    @property
    def tags(self):
        return set(self._tags)

    @tags.setter
    def tags(self, v):
        self._tags = set(v)

    @property
    def path(self):
        up = self._parent
        return "/" if up is None else ("" if up._parent is None else up.path) + "/" + self._name

    @property
    def children(self):
        return [o for o in self._kids if not o.utility]

    @property
    def numChildrenRecursive(self):
        return sum(1 + o.numChildrenRecursive for o in self._kids)

    def _edge(self, side):
        """Operators behind the connectors of a component."""
        own = [k for k in self._kids if re.fullmatch(side + "(CHOP|TOP|SOP|POP|DAT|MAT)", k.OPType)]
        # Measured in build 2025.33230: equal places count by name, and digits in it as one number.
        parts = lambda k: [(0, int(p)) if p.isdigit() else (1, p) for p in re.findall(r"[0-9]+|[^0-9]", k.name)]
        return sorted(own, key=lambda k: (k._pars["connectorder"].__dict__["_val"], parts(k), k.id))

    def _row(self):
        """Sources of all inputs, as operator and connector number."""

        def end(w):
            if w is None or not w[0]._valid or not isinstance(w[1], int) and not w[1]._valid:
                return None
            return w if isinstance(w[1], int) else (w[0], w[0]._edge("out").index(w[1]))

        return [end(k._outer) for k in self._edge("in")] if self.isCOMP else [end(w) for w in self._wires]

    @property
    def inputConnectors(self):
        if self.isCOMP:
            return [Connector(self, i, True) for i in range(len(self._edge("in")))]
        n = min(self.maxInputs, len(self._wires) + 1) if self.maxInputs > 100 else self.maxInputs
        return [Connector(self, i, True) for i in range(n)]

    @property
    def outputConnectors(self):
        return [Connector(self, i, False) for i in range(len(self._edge("out")))] if self.isCOMP else [Connector(self, 0, False)]

    @property
    def text(self):
        return self._text

    @text.setter
    def text(self, v):
        # Every line is a row of a table.
        self._text = "".join(r + "\n" for r in v.splitlines()) if self.isTable else v

    @property
    def module(self):
        m = types.ModuleType(self.path)
        m.me = self
        if self.storage.get("__module") is None or self.storage["__module"][0] != self._text:
            exec(compile(self._text, self.path, "exec"), m.__dict__)
            self.storage["__module"] = (self._text, m)
        return self.storage["__module"][1]

    def _trim(self):
        while self._wires and self._wires[-1] is None:
            self._wires.pop()

    def _changed(self):
        hook = td.hooks.get("changed")
        if hook:
            hook(self)

    def parent(self):
        return self._parent

    def pars(self, pattern):
        # The declared interface requires the pattern.
        return [p for n, p in self._pars.items() if fnmatch.fnmatchcase(n, pattern)]

    def _find(self, name):
        """The first operator of this name in here. TouchDesigner finds it at once, so a large network must not make the stand-in slow."""
        kids, names = self._kids, self._names
        for k in kids[self._counted:]:
            names.setdefault(k._name, k)
        self._counted = len(kids)
        return names.get(name)

    def op(self, path):
        o = self
        for part in path.split("/"):
            if part == "..":
                o = o._parent
            elif part:
                o = o._find(part)
                if o is None:
                    return None
        return o

    def ops(self, pattern, includeUtility=False):
        return list(self._kids)

    def create(self, kind, name=None, initialize=True):
        if not self._valid:
            raise td.tdError("the component was deleted")
        hook = td.hooks.get("create")
        if hook:
            hook(self, kind, name)
        if kind in UNLISTED:
            raise td.tdError("Invalid number or type of arguments.")
        o = OP(kind, name, self)
        self._kids.append(o)
        # Observed in build 2025.33230.
        o.name = name + "1" if kind == "buttonCOMP" else name
        if td.hooks.get("made"):
            td.hooks["made"](o)
        if kind == "annotateCOMP":
            page = o.appendCustomPage("Text")
            [page.appendStr(k) for k in ("Titletext", "Bodytext", "Mode")]
            o._kids.append(OP("textTOP", "text1", o))
        if kind == "glslTOP":
            for own, what in (("textDAT", "_pixel"), ("infoDAT", "_info")):
                d = OP(own, name + what, self)
                d.dock = o
                self._kids.append(d)
                # Measured in 2025.33230: side by side below it.
                d.nodeX, d.nodeY = o.nodeX + 160 * len(o.docked), o.nodeY - 120
                o.docked.append(d)
            d.par.op = name
        if kind == "geometryCOMP":
            o._kids.append(OP("torusSOP", "torus1", o))
            o._kids[-1]._flags.update(render=True, display=True)
            o._flags.update(render=True, display=True)
        if kind == "nullCOMP":
            o._kids.append(OP("nullSOP", "null1", o))
        return o

    def changeType(self, t):
        """The operator stays where it is with its name, and what both classes have keeps its value."""
        if td.hooks.get("change"):
            td.hooks["change"](self, t)
        n = OP(t.OPType, self._name, self._parent)
        for k in set(n._pars) & set(self._pars):
            n._pars[k].__dict__["_val"] = self._pars[k].__dict__["_val"]
        self._parent._kids[self._parent._kids.index(self)], self._valid = n, False
        self._parent._names, self._parent._counted = {}, 0
        return n

    def destroy(self):
        if td.hooks.get("forget"):
            # Perhaps a parameter loses its text together with the operator that it names.
            for o in td.everything():
                for p in o._pars.values():
                    if p.isOP and p.__dict__["_val"] and os.path.normpath(os.path.join(o._parent.path if o._parent else "/", str(p.__dict__["_val"]))) == self.path:
                        p.__dict__["_val"] = ""
        for o in list(self._kids):
            # One may have gone with another one that it was docked at.
            if o._valid:
                o.destroy()
        for d in list(self.docked):
            d.destroy()
        for o in self._parent._kids:
            o._above = None if o._above is self else o._above
            o._wires[:] = [None if w and w[0] is self else w for w in o._wires]
            o._trim()
        self._parent._kids.remove(self)
        self._parent._names, self._parent._counted = {}, 0
        self._valid = False
        if self._flags.get("export"):
            self._export()

    def setInputs(self, ops):
        if self.isCOMP:
            for c, o in zip(self.inputConnectors, ops):
                c.connect(o.outputConnectors[0]) if o is not None else c.disconnect()
            return
        row = [None if o is None else (o, 0) for o in ops]
        self._wires[:] = [w for w in row if w] + self._wires[len(row):] if self.closes_gaps else row
        self._trim()

    def store(self, k, v):
        plain(v)
        json.dumps(v)
        self.storage[k] = v

    def unstore(self, k):
        self.storage.pop(k, None)

    def save(self, path):
        with open(path, "w", encoding="utf-8") as f:
            json.dump({"tox": self.name, "texts": {o.name: o.text for o in self._kids}, "storage": {k: v for k, v in self.storage.items() if k != "__module"},
                       "parameters": {p.name: p.val for p in self.customPars}}, f)

    def errors(self, recurse=False):
        return ""

    warnings = errors
    _noted = ("", "")

    def scriptErrors(self, recurse=False):
        """As observed in 2025.33230: what was noted for this text of the DAT. Another text forgets it."""
        return self._noted[1] if self._noted[0] == self._text else ""

    # A deliberately tiny evaluation for the smoke test: constant, gain, null and lag at rest.
    def cook(self, force=False):
        self.totalCooks += 1
        self._run_callbacks()
        if self._flags.get("export"):
            self._export()

    def _run_callbacks(self):
        """As observed in 2025.33230: an exception in `onCook` is noted at the DAT with the code, the second time as a warning too. The operator itself
        says nothing."""
        code = self._parent._find(self._pars["callbacks"].__dict__["_val"]) if self.OPType.startswith("script") and "callbacks" in self._pars else None
        if code is None or not code._text:
            return
        there = {}
        exec(compile(code._text, code.path, "exec"), there)
        try:
            there["onCook"](self)
        except Exception as e:  # noqa: BLE001 - the code of a test may raise anything
            text = "Traceback (most recent call last):\n  File \"%s\", line 2, in onCook\n%s: %s\n (%s)" % (code.path, type(e).__name__, e, code.path)
            code._noted = (code._text, "  Error: " + text + ("\nWarning: " + text if code.scriptErrors() else ""))

    def _value(self):
        if self._kept is not None:
            return self._kept
        if self.bypass:
            w = self._wires[0] if self._wires else None
            return w[0]._value() if w and isinstance(w[1], int) else 0.0
        d = {k: p.__dict__["_val"] for k, p in self._pars.items()}
        w = self._outer or (self._wires[0] if self._wires else None)
        up = 0.0 if w is None else w[0]._value() if isinstance(w[1], int) else w[1]._value()
        return {"constantCHOP": lambda: d["const0value"], "mathCHOP": lambda: up * d["gain"]}.get(self.OPType, lambda: up)()

    numSamples, rate, width, height = 1, 60.0, 64, 64

    def chans(self):
        c = Connector(self, 0, False)
        c.name = "chan1"
        c.__class__ = type("Channel", (Connector,), {"__getitem__": lambda s, i: s.owner._value()})
        return [c]

    def loadByteArray(self, data, unwired=False, pattern=None, password=None):
        """Reads the invented format of `tox` below. The real format is not public."""
        touch()
        assert isinstance(data, bytearray) and unwired
        if not bytes(data).startswith(TOX):
            raise td.tdError("not a component file")

        def build(v, up):
            o = OP(v["type"], v["name"], up)
            up._kids.append(o)
            o.name = v["name"]
            for page, style, name, more in v.get("custom", []):
                getattr(next((p for p in o.customPages if p.name == page), None) or o.appendCustomPage(page), "append" + style)(name)
                p = o._pars[name] if name in o._pars else None
                for k, x in more.items():
                    p.__dict__["_val" if k == "val" else k] = x
                if p is not None and "val" not in more:
                    p.__dict__["_val"] = p.default
            for k, x in v.get("pars", {}).items():
                o._pars[k].__dict__["_val"] = x
            o.storage.update(json.loads(json.dumps(v.get("storage", {}))))
            o._tags, o._text = set(v.get("tags", [])), v.get("text", "")
            for k in v.get("kids", []):
                build(k, o)
            for k in v.get("kids", []):
                child = next(c for c in o._kids if c._name == k["name"])
                child._wires = [(next(c for c in o._kids if c._name == w), 0) for w in k.get("wires", [])]
            return o

        v = json.loads(bytes(data)[len(TOX):])
        o = build(v, self)
        td.loaded.append((self.path, v["name"]))
        if v.get("fails") and self.path != "/tdl_bridge/probe":
            raise td.tdError("the component stops while it loads")
        return o

    def saveByteArray(self, kind, quality=1.0):
        return bytearray(b"\xff\xd8fake\xff\xd9")


# Beginning of a stand-in for a component file. It only exists in tests: nobody but TouchDesigner can write a real one.
TOX = b"STAND-IN FOR A TOX\n"


def tox(name, kind="baseCOMP", **more):
    """A file with one component. `custom` lists its parameters as (page, style, name, fields), `kids` what is inside."""
    return TOX + json.dumps(dict(more, name=name, type=kind)).encode()


class Finder:
    TDResources = None

    def __call__(self, path):
        touch()
        return td.root if path == "/" else td.root.op(path)


def copy(o, up):
    """An equal operator with new numbers, with everything in it."""
    n = OP(o.OPType, o._name, up)
    for x in o.customPages:
        n.appendCustomPage(x.name)
    for p in o.customPars:
        page = next(x for x in n.customPages if x.name == p.page.name)
        q = Par.__new__(Par)
        q.__dict__.update(p.__dict__, owner=n, page=page, _page=page, exportOP=None, exportSource=None)
        n._pars[p.name] = q
        n.customPars.append(q)
    for s in vars(o.seq):
        getattr(n.seq, s).numBlocks = getattr(o.seq, s).numBlocks
    for k, p in o._pars.items():
        n._pars[k].__dict__.update({f: p.__dict__[f] for f in ("_val", "_expr", "_bind", "_mode")})
    n.storage = json.loads(json.dumps({k: v for k, v in o.storage.items() if k != "__module"}))
    n._tags, n._text, n.nodeX, n.nodeY, n.comment = set(o._tags), o._text, o.nodeX, o.nodeY, o.comment
    n._flags, n._kept = dict(o._flags), o._kept
    n._kids = [copy(x, n) for x in o._kids]

    def moved(w):
        if w is None:
            return None
        to = n._kids[o._kids.index(w[0])]
        return (to, w[1] if isinstance(w[1], int) else to._kids[w[0]._kids.index(w[1])])

    for x, y in zip(o._kids, n._kids):
        y._wires = [moved(w) for w in x._wires]
        y._above = n._kids[o._kids.index(x._above)] if x._above else None
        for a, b in zip(x._kids, y._kids):
            b._outer = moved(a._outer)
    return n


def fill(clone, master):
    """What TouchDesigner does with a clone: copies of everything in its master, with their tags and storage."""
    clone._kids = copy(master, clone._parent)._kids
    for o in clone._kids:
        o._parent = clone


class TD(types.ModuleType):
    """The module object. `frame()` stands for one frame of the application."""

    def __init__(self):
        super().__init__("td")
        self.op, self.hooks, self.follow_renames = Finder(), {}, True
        self.tdError = RuntimeError
        self.app = types.SimpleNamespace(build="2025.33550", version="2025", osName="Windows", product="FakeTouchDesigner")
        self.project = types.SimpleNamespace(folder=".", name="fake.toe")
        self._runs, self.paused = [], False
        self.absTime = types.SimpleNamespace(frame=1000)
        # Every component file that was loaded: (where, name). Its code would have run then.
        self.loaded = []
        for n, c in CLASSES.items():
            (least, most), here = wires(n), n != "svgTOP"
            more = {"OPType": n, "family": c["family"], "minInputs": least, "maxInputs": most, "supported": here, "isCustom": bool(c.get("custom"))}
            setattr(self, n, type(n, (), more))

    @property
    def families(self):
        out = {}
        for n, c in CLASSES.items():
            if n not in UNLISTED:
                out.setdefault(c["family"], []).append(getattr(self, n, None) or type(n, (), {}))
        return out

    def isMainThread(self):
        return threading.get_ident() == MAIN

    def passive(self, o):
        return o

    def run(self, f, *args, delayMilliSeconds=0, wallTime=False, delayRef=None, **_):
        touch()
        assert wallTime, "a paused timeline would stop this"
        self._runs.append((f, args))

    def everything(self):
        stack = [self.root]
        while stack:
            o = stack.pop()
            yield o
            stack.extend(o._kids)

    def new_project(self):
        self.root = OP("baseCOMP", "", None)
        self.root.create("containerCOMP", "project1")
        self._runs.clear()

    def reopen(self, onstart=True):
        """Saves and opens the project: equal content, new objects, new numbers, nothing left running."""
        old = self.root

        for o in list(self.everything()):
            o._valid = False
        self.root = copy(old, None)
        self._runs.clear()
        for o in list(self.everything()):
            if onstart and o.OPType == "executeDAT" and o._pars["active"].val and o._pars["start"].val:
                o.module.onStart()

    def duplicate(self, o, name):
        """Copy and paste: storage and tags travel along."""
        n = o.parent().create(o.OPType, name)
        for k, p in o._pars.items():
            n._pars[k].__dict__.update({f: p.__dict__[f] for f in ("_val", "_expr", "_bind", "_mode")})
        n.storage = json.loads(json.dumps({k: v for k, v in o.storage.items() if k != "__module"}))
        n._tags, n._wires = set(o._tags), list(o._wires)
        return n

    def frame(self):
        self.absTime.frame += 1
        runs, self._runs = self._runs, []
        for f, args in runs:
            f(*args)
        for o in list(self.everything()):
            if o._valid and o.OPType == "executeDAT" and o._pars["active"].val and o._pars["framestart"].val and not self.paused:
                o.module.onFrameStart(0)


td = TD()
td.new_project()
sys.modules["td"] = td
