"""The only module that touches TouchDesigner objects. Every method runs on the main thread and returns plain data.

API facts used here come from the offline help and the TDI stubs of build 2025.33550. They were not observed.
"""
import fnmatch
import json
import math
import posixpath
import re
import struct
import time

import hashlib

from . import canon

KEY = "tdl_bridge"
# Handle of a managed component that does not exist yet.
NEW = "new"
SYSTEM = ("/sys", "/ui", "/local", "/perform")
# Operator names in a parameter: `clock`, `../clock`, `../leg/knee`. Patterns and lists are left alone.
NAMES = re.compile(r"(\.\./)*[A-Za-z_]\w*(/[A-Za-z_]\w*)*", re.ASCII)
# End of the logical id of a component whose contents belong to the program.
INSIDE = "/@"
# Field of a component that lists its controls as JSON text. Their positions belong to the person who moves them.
CONTROLS = "@controls"
PAGE = "Controls"
# Which parameter page a person looks at. That is no edit.
VIEW = "pageindex"
# Beginning of the field for a switch of an operator, such as `@flag.render`, and the switches that a plan may move.
FLAG = "@flag."
SWITCHES = ("render", "display", "viewer", "bypass", "lock", "allowCooking", "activeViewer")
# Switches that people move while they work. A plan sets them on new operators only, and nothing remembers them.
PERSONAL = ("activeViewer",)
# Field of a component that holds nothing of what TouchDesigner puts into a new one, and its only value.
INITIAL, EMPTY = "@initial", "empty"
# Field of a component from a file: which file, as JSON text. Its parameters and wires belong to the program, its inside to nobody here.
TOX = "@tox"
# Name of the managed root itself. It is listed only when it has controls.
ROOT = "."
# Kind in the list, style in TouchDesigner, last letters of the parameters. A `pick` has the style that it names itself.
KINDS = {
    "float": ("Float", ""), "int": ("Int", ""), "toggle": ("Toggle", ""), "pulse": ("Pulse", ""), "momentary": ("Momentary", ""), "choice": ("Menu", ""),
    "combo": ("StrMenu", ""), "text": ("Str", ""), "file": ("File", ""), "savefile": ("FileSave", ""), "folder": ("Folder", ""), "header": ("Header", ""),
    "color": ("RGB", "rgb"), "rgba": ("RGBA", "rgba"), "xy": ("XY", "xy"), "xyz": ("XYZ", "xyz"), "xyzw": ("XYZW", "xyzw"), "uv": ("UV", "uv"),
    "uvw": ("UVW", "uvw"), "wh": ("WH", "wh"),
}  # fmt: skip
PICKS = ("OP", "CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP", "TOPMulti")
QUOTED = re.compile(r"""['"]([^'"]{1,300})['"]""")
WILD = re.compile(r"[*?\[^|]")


class HostError(RuntimeError):
    """TouchDesigner did not do what was asked."""


def controls(text):
    """The checked list of controls in a field, or ValueError."""
    number = lambda x: isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)  # noqa: E731
    word = lambda x: isinstance(x, str) and len(x) < 1000  # noqa: E731
    flag = lambda x: isinstance(x, bool)  # noqa: E731
    more = {"label": word, "page": word, "help": word, "enable": word, "line": flag, "locked": flag, "clamp": flag, "min": number, "max": number, "of": PICKS.__contains__,
            "choices": lambda x: isinstance(x, list) and all(map(word, x)), "default": lambda x: True, "kind": word, "name": word}  # fmt: skip

    def good(r):
        kind, d = r["kind"], r.get("default")
        letters = "" if kind == "pick" else KINDS[kind][1]
        if not all(k in more and more[k](v) for k, v in r.items()) or not re.fullmatch(r"[A-Z][a-z0-9]{0,80}", r["name"]) or "label" not in r:
            return False
        if kind in ("header", "pulse", "momentary"):
            return "default" not in r
        if letters:
            return isinstance(d, list) and len(d) == len(letters) and all(map(number, d))
        if kind in ("float", "int"):
            inside = r["min"] <= d <= r["max"] or r.get("clamp") is False
            return number(d) and r["min"] < r["max"] and inside and (kind == "float" or all(type(x) is int for x in (d, r["min"], r["max"])))
        if kind == "toggle":
            return flag(d)
        return word(d) and (kind != "pick" or "of" in r) and (kind not in ("choice", "combo") or len(r["choices"]) > 0) and (kind != "choice" or d in r["choices"])

    try:
        rows = json.loads(text)
        fine = isinstance(rows, list) and 0 < len(rows) <= 500 and all(good(r) for r in rows)
        names = [n for r in rows for n in parts(r)] if fine else []
        fine = fine and len(set(names)) == len(names) and all(r.get("enable", names[0]) in names for r in rows)
    except (KeyError, TypeError, ValueError, AttributeError, IndexError):
        fine = False
    if not fine:
        raise ValueError("not a list of controls that this bridge knows")
    return rows


def parts(r):
    """Names of the parameters of one control."""
    return [r["name"] + c for c in ("" if r["kind"] == "pick" else KINDS[r["kind"]][1])] or [r["name"]]


def style(r):
    return r["of"] if r["kind"] == "pick" else KINDS[r["kind"]][0]


def reads(name):
    """What `Par.style` says. Observed in build 2025.33230: two or three numbers have the style of four."""
    return {"XY": "XYZW", "XYZ": "XYZW", "UV": "UVW", "RGB": "RGBA"}.get(name, name)


def block(sequences, name):
    """A parameter of a later block of a numbered sequence: (sequence, index, the same parameter in the first block), or None."""
    for s in sequences:
        m = re.fullmatch(r"([1-9][0-9]{0,2})(\D\w*)?", name[len(s):]) if name.startswith(s) else None
        if m:
            return s, int(m[1]), "%s0%s" % (s, m[2] or "")
    return None


# Flags that change what a network does. Whether a viewer is open is only a look.
FLAGS = ("bypass", "lock", "display", "render", "allowCooking")
# Fields of a parameter that a control sets and that return when an adopted one is given back.
LOOK = ("label", "help", "enableExpr", "startSection", "readOnly", "min", "max", "normMin", "normMax", "clampMin", "clampMax", "default")
# A control named in code: `op('box').par.Speed`, `me.par['Speed']`.
READS = re.compile(r"""\.pars?(?:\.|\[\s*['"]|\(\s*['"])([A-Z][a-z0-9]*)""", re.ASCII)


def fate(f):
    """What may happen to one custom parameter, and whether that needs a yes. The same table as `kernel/own.rs`."""
    if not f["exists"]:
        return ("make" if f["wanted"] else "nothing"), False
    lost = f["moved"] and not f["survives"]
    if f["origin"] != "program":
        if not f["wanted"]:
            return ("release" if f["origin"] == "adopted" else "nothing"), False
        if not f["fits"]:
            return "refuse", False
        if f["origin"] == "person":
            return "adopt", True
    elif not f["wanted"]:
        return "remove", bool(f["moved"] or f["used"])
    # Only the operator that exports can give an export back, so nothing may take it away here.
    if f.get("exported") and (lost or not f["fits"]):
        return "refuse", False
    if not f["fits"]:
        return "remake", bool(lost or f["used"])
    return ("reset", True) if lost else ("keep", False)


def approval(what, component, name):
    """Text that a person approves for the parameter `name` of the component with this logical id."""
    return "%s:%s#%s" % ({"adopt": "adopt", "remove": "delete"}.get(what, "reset"), component, name)


def limits(k):
    """Lowest and highest number of a control as TouchDesigner gets them, and whether each one holds or is only the end of the slider."""
    d = k["default"] if isinstance(k["default"], list) else []
    return k.get("min", min(0.0, *d) if d else 0.0), k.get("max", max(1.0, *d) if d else 1.0), k.get("clamp", "min" in k), k.get("clamp", "max" in k)


def gift(g):
    """What happens to an operator that TouchDesigner put into a new component, and whether that needs a yes. The same table as `kernel/own.rs`."""
    if not g["asked"] and not g["leaves"]:
        return "stays", False
    if g["fresh"]:
        return "goes", False
    return ("goes", True) if g["untouched"] and not g["used"] else ("refuse", False)


def flag(o, name):
    """Value of a switch, or None for an operator that does not have it."""
    try:
        v = getattr(o, name)
    except Exception:  # noqa: BLE001 - which error TouchDesigner raises is not documented
        return None
    return None if v is None else bool(v)


def _close(a, b):
    """True when `b` is `a` after storage as a single precision number."""
    try:
        return math.isfinite(b) and struct.unpack("f", struct.pack("f", a))[0] == struct.unpack("f", struct.pack("f", b))[0]
    except (OverflowError, struct.error, TypeError):
        return False


def load_token(path, sha):
    """What a person approves before the code in a file may run."""
    return "load:%s#%s" % (path, sha)


def loads(kind, field):
    """Whether TouchDesigner itself loads the file that this parameter names, as a component with everything in it."""
    return field == "externaltox" and kind.endswith("COMP") or kind == "engineCOMP" and field == "file"


def unchecked(kind, logical, field, v):
    """What a person approves before TouchDesigner loads a file of its own computer, whose content nobody checked. None if it loads nothing."""
    if not loads(kind, field) or v.get("mode") == "default":
        return None
    if v.get("mode") != "constant":
        return "load:%s.%s#unchecked" % (logical, field)
    text = v.get("value")
    return "load:%s#unchecked" % text if isinstance(text, str) and text.strip() else None


# Stands for the readers of a parameter in a project that is too large to search. It counts as one.
UNKNOWN = "unknown operators, because the project is too large to search"
TEXTS = ("ParStr", "ParFile", "ParFileSave", "ParFolder", "ParStrMenu")


def carries(have, to):
    """Whether a parameter of a component goes over to another version of its file: `yes`, `no` or `gone`. The same table as `carries` in
    `plan.rs`. `have` holds type, style and driver; without a driver only the kind counts. `to` is the new parameter or None."""
    if to is None:
        return "gone"
    a, b, d = have["type"], to["type"], have.get("driver")
    if a != b and (a, b) != ("ParInt", "ParFloat") and not (a in TEXTS and b in TEXTS):
        return "no"
    family = lambda s: s.replace("Multi", "")  # noqa: E731
    if b == "ParOP" and family(to["style"]) not in ("OP", family(have["style"])):
        return "no"
    if d is None or d["mode"] != "constant":
        return "yes"
    v = d["value"]
    if b == "ParMenu":
        return "yes" if v in (to.get("menu") or []) else "no"
    if b in ("ParInt", "ParFloat"):
        low, high = to.get("range") or (None, None)
        return "no" if low is not None and v < low or high is not None and v > high else "yes"
    if b == "ParOP" and have["style"].endswith("Multi") and not to["style"].endswith("Multi"):
        return "yes" if len(str(v).split()) < 2 else "no"
    return "yes"


def tox(text):
    """The checked parts of the field `@tox`, or ValueError."""
    try:
        v = json.loads(text)
        good = isinstance(v, dict) and set(v) == {"base", "path", "sha256"} and all(isinstance(x, str) for x in v.values())
        good = good and re.fullmatch(r"[a-z]\w*COMP", v["base"], re.ASCII) and re.fullmatch(r"[0-9a-f]{64}", v["sha256"]) and 0 < len(v["path"]) < 1000
    except (TypeError, ValueError):
        good = False
    if not good:
        raise ValueError("not a component file that this bridge knows")
    return v


class Host:
    def __init__(self, td, bridge, session):
        # Files that a client gave, by hash, and what their components look like from outside.
        self.files, self._kept, self._tox = {}, {}, {}
        self.td, self.bridge, self.session = td, bridge, session
        self._seen, self._bound, self._probes, self._modes, self._moves = {}, {}, {}, None, {}

    # ---- process facts

    def main(self):
        if not self.td.isMainThread():
            raise RuntimeError("TouchDesigner objects belong to the main thread")

    def facts(self):
        self.main()
        app = self.td.app
        build = str(app.build)
        if "." not in build:
            build = "%s.%s" % (app.version, build)
        name = str(app.osName)
        platform = "Windows" if name.lower().startswith("win") else name
        product = str(getattr(app, "product", ""))
        return {"build": build, "platform": platform, "product": product, "modeled": product not in ("TouchDesigner", "TouchPlayer", "TouchEngine")}

    def modes(self):
        """The enumeration of parameter modes, taken from a parameter: the help shows it only as a global name in DATs."""
        if self._modes is None:
            self._modes = type(self.td.op("/").pars("*")[0].mode)
        return self._modes

    # ---- identity

    def handle(self, o):
        """Session-scoped instance identity. A new object that reuses a number gets a new generation."""
        n = o.id
        known = self._seen.get(n)
        if known is None:
            self._seen[n] = known = (o, 0)
        elif not known[0].valid:
            self._seen[n] = known = (o, known[1] + 1)
        return "%s:%d" % (self.session, n) + (".%d" % known[1] if known[1] else "")

    def record(self, o):
        r = o.storage.get(KEY)
        return dict(r) if isinstance(r, dict) else None

    def _claims(self, objects, root, scope):
        """Logical id per operator, for claims that are beyond doubt, and the reason for every other claim."""
        rows, by_id = [], {}
        for o in objects:
            r = self.record(o)
            if r is None or r.get("project") != scope.project or scope.tag not in o.tags or not isinstance(r.get("id"), str):
                continue
            rows.append((o, r))
            by_id.setdefault(r["id"], []).append((o, r))
        good, doubt = {}, {}
        for o, r in rows:
            slot, rivals = (root.path, scope.project, r["id"]), by_id[r["id"]]
            if r.get("session") == self.session:
                ok = r.get("op") == o.id
                why = "copied"
            elif slot in self._bound:
                ok = self._bound[slot] == self.handle(o)
                why = "copied"
            else:
                # First sight after the project was opened again: only a claim without a rival is taken.
                ok, why = len(rivals) == 1, "claimed twice"
            if ok:
                good[o.id] = r["id"]
                self._bound[slot] = self.handle(o)
            else:
                doubt[o.id] = why
        return good, doubt

    def _all(self, root, scope):
        """Every operator of the root by name, and the claims. The contents of a component that the program made belong
        to it, with the name `component/operator`. What is inside other components is not followed."""
        found, open_ = {o.name: o for o in root.children}, {}
        while True:
            good, doubt = self._claims(found.values(), root, scope)
            more = {n: o for n, o in found.items() if n not in open_ and o.isCOMP and good.get(o.id, "").endswith(INSIDE)}
            if not more:
                return found, good, doubt, open_
            open_.update(more)
            found.update({"%s/%s" % (n, x.name): x for n, o in more.items() for x in o.children})

    # ---- root

    def root(self, scope):
        self.main()
        return self.td.op(scope.root)

    def root_problem(self, scope):
        """Why nothing can be managed there, or None. A missing component is no problem: it is created on demand."""
        self.main()
        o, path = None, ""
        for part in scope.root.split("/")[1:]:
            path += "/" + part
            x = self.td.op(path)
            if x is None:
                break
            o = x
            if not o.isCOMP:
                return "cannot be used: %s is not a component" % o.path
        if self.bridge is not None and self.bridge.valid and o is not None:
            a, b = o.path + "/", self.bridge.path + "/"
            if a.startswith(b) or b.startswith(scope.root + "/"):
                return "overlaps the bridge"
        if o is not None:
            if o.isPrivate or o.lock:
                return "cannot be used: %s is locked" % o.path
            p = o.par["clone"]
            if p is not None and not p.isDefault:
                return "cannot be used: %s is a clone" % o.path
        return None

    def root_object(self, scope):
        o = self.root(scope)
        return {"handle": NEW if o is None else self.handle(o), "owner": scope.tag}

    def create_root(self, scope):
        """The component with everything above it that is missing."""
        up, path = self.td.op("/"), ""
        for part in scope.root.split("/")[1:]:
            path += "/" + part
            o = self.td.op(path)
            if o is None:
                o = up.create("baseCOMP", part)
                if o.name != part:
                    got = o.name
                    o.destroy()
                    raise HostError("TouchDesigner named the new component %s instead of %s" % (got, part))
            up = o

    def _mark(self, o, scope, extra):
        r = {"v": 1, "project": scope.project, "session": self.session, "op": o.id, "assigned": {}}
        r.update(extra)
        o.store(KEY, r)
        o.tags = set(o.tags) | {scope.tag}
        if scope.tag not in o.tags or self.record(o) != r:
            raise HostError("ownership of %s could not be recorded" % o.path)

    def unmark(self, o, scope):
        self.main()
        o.unstore(KEY)
        o.tags = set(o.tags) - {scope.tag}

    # ---- reading

    def _local(self, root, other):
        return other.path[len(root.path) + 1:] if other.path.startswith(root.path + "/") else other.path

    @staticmethod
    def _inward(root, o, text):
        """Name from the root for what an operator parameter of `o` holds. Text in the root is such a name already."""
        up, words = o.parent().path, text.split()
        if up == root.path or not words or not all(NAMES.fullmatch(w) or w.startswith("/") for w in words) or len(words) == 1 and text.startswith("/"):
            return text
        out = []
        for w in words:
            path = posixpath.normpath(posixpath.join(up, w))
            out.append(path[len(root.path) + 1:] if path.startswith(root.path + "/") else w)
        return " ".join(out) if len(words) > 1 else out[0]

    @staticmethod
    def _outward(root, o, name):
        """Inverse of `_inward`: TouchDesigner reads the parameter from the network that holds `o`."""
        up, words = o.parent().path, name.split()
        if up == root.path or not words or not all(NAMES.fullmatch(w) or w.startswith("/") for w in words) or words[0].startswith("."):
            return name
        out = [w if w.startswith(("/", ".")) else posixpath.relpath(root.path + "/" + w, up) for w in words]
        return " ".join(out) if len(words) > 1 else out[0]

    def rests(self, p):
        """Whether one parameter holds its default. `isDefault` speaks for a whole group, such as the three numbers of a color."""
        constant = self.modes().CONSTANT
        return p.mode == constant and (p.isDefault or getattr(p, "defaultMode", constant) == constant and p.val == p.default)

    def driver(self, root, p, assigned=None):
        """Host form of a parameter. Reads what was authored; evaluates nothing."""
        mode = self.modes()
        if p.mode == mode.EXPRESSION:
            return {"mode": "expression", "expr": str(p.expr)}
        if p.mode == mode.BIND:
            return {"mode": "bind", "expr": str(p.bindExpr)}
        if p.mode == mode.EXPORT:
            source, by = p.exportSource, p.exportOP
            index = getattr(source, "index", None)
            if by is not None and by.isCHOP and isinstance(index, int):
                return {"mode": "export", "source": self._local(root, by), "channel": index}
            return {"mode": "foreign_export", "by": None if by is None else by.path}
        if p.mode != mode.CONSTANT:
            return {"mode": "unknown", "text": str(p.mode)}
        v = p.val
        if hasattr(v, "path") and hasattr(v, "isCOMP"):
            v = self._local(root, v)
        elif p.isOP and isinstance(v, (list, tuple)):
            v = " ".join(self._local(root, x) if hasattr(x, "path") else str(x) for x in v)
        elif p.isOP and isinstance(v, str):
            v = self._inward(root, p.owner, v)
        if p.isToggle:
            v = bool(v)
        elif isinstance(v, bool) or v is None:
            v = "" if v is None else v
        elif isinstance(v, int):
            v = int(v)
        elif isinstance(v, float):
            if not math.isfinite(v):
                return {"mode": "unknown", "text": repr(v)}
            pair = (assigned or {}).get(p.name)
            if isinstance(pair, (list, tuple)) and len(pair) == 2 and pair[1] == v:
                v = pair[0]
        else:
            v = str(v)
        return {"mode": "constant", "value": v}

    def inputs(self, root, o):
        out = []
        for c in o.inputConnectors:
            wires = c.connections
            out.extend({"src": self._local(root, w.owner), "out": w.index} for w in wires)
            if not wires:
                out.append(None)
        while out and out[-1] is None:
            out.pop()
        return out

    @staticmethod
    def _inside(o):
        """What a component contains, to tell the contents that TouchDesigner supplies from work that was added."""
        return [o.numChildrenRecursive] + sorted("%s %s" % (c.name, c.OPType) for c in o.children)

    @staticmethod
    def _everything(o):
        """Operators directly in this one, with the annotations that `children` leaves out."""
        return [x for x in o.ops("*", includeUtility=True) if x.parent().path == o.path] if o.isCOMP else []

    def _state(self, o):
        """Digest of an operator with everything a person can change about it, except its place and its look in the network editor."""
        up, mode = o.parent(), self.modes()
        params = {}
        for p in o.pars("*"):
            if not (p.isPulse or p.isMomentary or p.style == "Header" or p.name == VIEW or p.mode == mode.CONSTANT and self.rests(p)):
                params[p.name] = self.driver(up, p)
        return canon.digest([
            o.OPType, params, self._controls(o, [p.name for p in o.customPars]), self.inputs(up, o), [bool(flag(o, f)) for f in FLAGS],
            sorted(str(t) for t in o.tags), {str(k): repr(v) for k, v in o.storage.items()}, str(self.td.passive(o).text) if o.isDAT else None,
            str(o.comment or ""), {c.name: self._state(c) for c in self._everything(o)},
        ])  # fmt: skip

    def _factory(self, o):
        """What is left in a component of the program of the operators that TouchDesigner put there: {name: `untouched`, `changed` or `unknown`}.
        An operator that a person made in the place of one is theirs and is left out, also if it is equal. Numbers of operators hold for one
        session, so after the project was opened again nobody can tell them apart."""
        r, out = self.record(o) or {}, {}
        made, who = r.get("made") or {}, r.get("who") or {}
        for c in o.children:
            if c.name not in made or self.record(c) is not None:
                continue
            handle, inside = who.get(c.name) or ("", "")
            known = handle.startswith(self.session + ":")
            if known and handle != self.handle(c):
                continue
            same = made[c.name] == self._state(c) and (not known or inside == self._who(c))
            out[c.name] = "changed" if not same else "untouched" if known else "unknown"
        return out

    def _who(self, o):
        """Digest of which operators are inside, at every depth."""
        tree = lambda x: [[self.handle(c), tree(c)] for c in sorted(self._everything(x), key=lambda c: c.name)]  # noqa: E731
        return canon.digest(tree(o))

    def notes_of_people(self, scope, name):
        """Annotations that a person put into a component. They are not part of the network that plans describe."""
        o = self.child(scope, name)
        mine = lambda x: (self.record(x) or {}).get("project") == scope.project  # noqa: E731
        plain = {c.id for c in o.children}
        return sorted(x.name for x in self._everything(o) if x.id not in plain and not mine(x))

    def _opaque(self, o, r, doubt, listed):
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
            # What is inside a component from a file belongs to the file, whatever happened there.
            file = (r or {}).get("tox")
            if o.children and not listed and not file:
                known = None
                if r is not None and not r.get("adopted"):
                    known = r.get("kids") or self.probe(o.OPType)["inside"]
                if self._inside(o) != known:
                    x["children"] = o.numChildrenRecursive
            if o.isPrivate and not file:
                x["private"] = True
            made = file["names"] if file else ((r or {}).get("controls") or {}).get("names", ())
            extra = [p for p in o.customPars if p.name not in made]
            if extra:
                x["custom_parameters"] = len(extra)
            wires = [w.owner.path for c in o.inputCOMPConnectors + o.outputCOMPConnectors for w in c.connections]
            if wires:
                x["component_wires"] = sorted(wires)
        return x

    def object(self, root, name, o, scope, logical, doubt, listed):
        r = self.record(o) if logical else None
        assigned = (r or {}).get("assigned") or {}
        params = {}
        own = (r or {}).get("controls") or {}
        if own:
            now = self._controls(o, own["names"])
            params[CONTROLS] = {"mode": "constant", "value": own["text"] if now == own["seen"] else json.dumps(now)}
        for p in o.pars("*"):
            if p.isCustom and p.name in own.get("names", ()):
                continue
            if p.isPulse or p.isMomentary or p.style in ("Header",) or p.name == VIEW and p.name not in assigned:
                continue
            if p.name not in assigned and self.rests(p):
                continue
            params[p.name] = self.driver(root, p, assigned)
        flags = {f: v for f, v in ((f, flag(o, f)) for f in SWITCHES) if v is not None}
        params.update((FLAG + f, {"mode": "constant", "value": v}) for f, v in flags.items() if FLAG + f in assigned)
        if INITIAL in assigned:
            params[INITIAL] = {"mode": "constant", "value": "filled" if self._factory(o) else EMPTY}
        file = (r or {}).get("tox")
        if file:
            params[TOX] = {"mode": "constant", "value": file["text"]}
        v = {
            "name": name,
            "class": file["class"] if file else o.OPType,
            "flags": flags,
            "handle": self.handle(o),
            "owner": scope.tag if logical else None,
            "logical_id": logical,
            "inputs": self.inputs(root, o),
            "params": params,
            "defaults_observed": True,
            "content": self.td.passive(o).text if o.OPType == "textDAT" else None,
            "position": [o.nodeX, o.nodeY],
        }
        if file and file["inside"] != self._inside(o):
            v["inside_changed"] = True
        if file:
            v["inside"] = canon.digest(self._inside(o))
        x = self._opaque(o, r, doubt, listed)
        up = o.parent()
        if logical is None and up.path != root.path:
            here = self._factory(up).get(o.name)
            if here is not None:
                x["factory"] = here
        if x:
            v["opaque"] = x
        return v

    def _root_row(self, root, scope):
        """The root as an operator, if the program gave it controls."""
        r = self.record(root)
        own = (r or {}).get("controls")
        if not own or r.get("project") != scope.project or not str(r.get("id")).endswith(INSIDE):
            return []
        now = self._controls(root, own["names"])
        return [{
            "name": ROOT, "class": "baseCOMP", "handle": self.handle(root), "owner": scope.tag, "logical_id": r["id"], "inputs": [],
            "params": {CONTROLS: {"mode": "constant", "value": own["text"] if now == own["seen"] else json.dumps(now)}},
            "defaults_observed": True, "content": None, "position": [0, 0],
        }]  # fmt: skip

    def children(self, scope, limit):
        """All operators of the root, plus the names of utility nodes, which are not described further."""
        root = self.root(scope)
        kids, good, doubt, open_ = self._all(root, scope)
        if len(kids) > limit:
            raise HostError("%s holds %d operators, the limit is %d" % (root.path, len(kids), limit))
        rows = [self.object(root, n, o, scope, good.get(o.id), doubt.get(o.id), n in open_) for n, o in kids.items()]
        rows += self._root_row(root, scope)
        inside = [("", root)] + [(n + "/", o) for n, o in open_.items()]
        extra = sorted(at + x.name for at, o in inside for x in o.ops("*", includeUtility=True) if x.parent().path == o.path and at + x.name not in kids)
        return sorted(rows, key=lambda r: r["name"]), extra

    # ---- who uses an operator

    def consumers(self, scope, owned, limit):
        """Static uses of each operator from outside the managed set: (wires, references, controls by parameter name), or None when unknown.

        Follows wires, operator parameters, quoted paths in expressions and paths in code DATs. A path that a
        script assembles at run time cannot be seen.
        """
        root = self.root(scope)
        names = list(self._all(root, scope)[0])
        wires, refs, named = {n: set() for n in names}, {n: set() for n in names}, {}
        listed = any((self.record(x) or {}).keys() & {"controls", "tox"} for x in [root, *(root.op(n) for n in names)] if x is not None and x.isCOMP)
        mine = self.bridge.path if self.bridge is not None and self.bridge.valid else None
        stack, seen, base = list(self.td.op("/").children), 0, root.path + "/"
        while stack:
            o = stack.pop()
            if o.path in SYSTEM or o.path == mine:
                continue
            seen += 1
            if seen > limit:
                return None
            if o.isCOMP and not self._sealed(o):
                stack.extend(o.children)
            me = o.path[len(base):] if o.path.startswith(base) else None
            # What TouchDesigner docks at an operator of the program comes and goes with it.
            if me in owned or o.dock is not None and self._local(root, o.dock) in owned:
                continue
            if listed:
                for n in self._reads(o):
                    named.setdefault(n, set()).add(o.path)
            for n in self._mentions(o, root, names):
                if me is None or not (me + "/").startswith(n + "/"):
                    refs[n].add(o.path)
            if me in wires:
                for c in o.inputConnectors:
                    for w in c.connections:
                        source = self._local(root, w.owner)
                        if source in wires:
                            wires[source].add(o.path)
        for c in root.outputConnectors:
            if c.connections and c.outOP is not None and c.outOP.name in wires:
                wires[c.outOP.name].update(w.owner.path for w in c.connections)
        return wires, refs, named

    def _sealed(self, o):
        """Whether the inside belongs to a file. Nobody looks there, not even for who uses what."""
        return bool((self.record(o) or {}).get("tox"))

    def _reads(self, o):
        """Names of controls that the code of an operator reads, of whatever component. A name that a script puts together cannot be seen."""
        mode = self.modes()
        text = [p.expr if p.mode == mode.EXPRESSION else p.bindExpr for p in o.pars("*") if p.mode in (mode.EXPRESSION, mode.BIND)]
        if o.isDAT and re.search(r"text|execute|script|table", o.OPType):
            text.append(self.td.passive(o).text)
        return {n for t in text for n in READS.findall(str(t or ""))}

    def _mentions(self, o, root, names):
        base = o.parent().path if o.parent() is not None else "/"
        hits, mode = set(), self.modes()
        for p in o.pars("*"):
            if p.mode == mode.CONSTANT:
                if p.isDefault or not (p.isOP or p.isString):
                    continue
                v = p.val
                # `^name` leaves an operator out, so it is no use of it.
                named = v if isinstance(v, (list, tuple)) else [v] if hasattr(v, "path") else str(v or "").split()
                for t in [x.path if hasattr(x, "path") else str(x) for x in named if not str(x).startswith("^")]:
                    hits |= self._resolve(t, base, root, names)
            else:
                text = p.expr if p.mode == mode.EXPRESSION else p.bindExpr if p.mode == mode.BIND else ""
                for t in QUOTED.findall(str(text or "")):
                    hits |= self._resolve(t, base, root, names)
                    if "parent" in text:
                        hits.update(n for n in names if posixpath.basename(n) == posixpath.basename(t))
        if o.isDAT and re.search(r"text|execute|script|table", o.OPType):
            text = self.td.passive(o).text
            if root.path in text or root.name in QUOTED.findall(text):
                hits.update(names)
            else:
                for t in QUOTED.findall(text):
                    hits |= self._resolve(t, base, root, names)
        return hits

    def _resolve(self, text, base, root, names):
        path = posixpath.normpath(text if text.startswith("/") else base + "/" + text)
        if not path.startswith(root.path + "/"):
            return set()
        rest = path[len(root.path) + 1:]
        first = rest.split("/")[0]
        if WILD.search(rest):
            return {n for n in names if fnmatch.fnmatchcase(n, first) or fnmatch.fnmatchcase(n, rest)} or set(names)
        # The nearest thing on the way that is known here.
        while rest and rest not in names:
            rest = posixpath.dirname(rest)
        return {rest} if rest else set()

    # ---- facts for checks before a write

    @staticmethod
    def _param(p):
        style = p.style
        kind = "bool" if p.isToggle else "menu" if style == "Menu" else "op" if p.isOP else "string" if p.isString or p.isMenu else None
        if kind is None:
            kind = "int" if p.isInt else "number" if p.isNumber or p.isFloat else "other"
        pulse = p.isPulse or p.isMomentary
        return {"style": "Pulse" if pulse else style, "kind": kind, "menu": list(p.menuNames or []) if kind == "menu" else None, "read_only": bool(p.readOnly)}

    @staticmethod
    def _sequences(o):
        return [p.name for p in o.pars("*") if p.style == "Sequence" and not p.isCustom]

    def _grow(self, o, b):
        """Makes the block `b`. The number of blocks from before is kept in the record."""
        q, r = getattr(o.seq, b[0]), self.record(o)
        r.setdefault("blocks", {}).setdefault(b[0], q.numBlocks)
        o.store(KEY, r)
        q.numBlocks = b[1] + 1

    def _shrink(self, o, name):
        """Takes away the last blocks that `_grow` made and that hold nothing any more."""
        b, r = block(self._sequences(o), name), self.record(o)
        least = (r.get("blocks") or {}).get(b[0]) if b else None
        if least is None:
            return
        q = getattr(o.seq, b[0])
        while q.numBlocks > least:
            last = [p for p in o.pars(b[0] + "*") if (block([b[0]], p.name) or (0, 0))[1] == q.numBlocks - 1]
            if any(p.name in r["assigned"] or not self.rests(p) for p in last):
                break
            q.numBlocks -= 1

    def _shape(self, o):
        return {
            "params": {p.name: self._param(p) for p in o.pars("*")},
            "sequences": self._sequences(o),
            "family": o.family,
            "max_inputs": o.maxInputs if not o.isCOMP else len(o.inputConnectors),
            "min_inputs": 0 if o.isCOMP else int(o.minInputs),
            "outputs": len(o.outputConnectors),
            "inside": self._inside(o) if o.isCOMP else None,
        }

    def shape(self, scope, name):
        return self._shape(self.child(scope, name))

    def switches(self, kind):
        """Switches that really move on operators of this class, tried on a throw-away one."""
        if kind not in self._moves:
            def look(o):
                good = set()
                for f in SWITCHES:
                    try:
                        old = bool(getattr(o, f))
                        setattr(o, f, not old)
                        if bool(getattr(o, f)) != old:
                            good.add(f)
                        setattr(o, f, old)
                    except Exception:  # noqa: BLE001 - an operator without this switch
                        pass
                return good

            self._moves[kind] = self._sample(kind, look)
        return self._moves[kind]

    def _sample(self, kind, look):
        """What `look` says about a throw-away operator inside the bridge, never inside the project."""
        self.main()
        pen = self.bridge.op("probe") or self.bridge.create("baseCOMP", "probe")
        pen.allowCooking = False
        try:
            o = pen.create(kind, "probe1")
            if o is None or o.OPType != kind or not o.supported:
                raise HostError("this TouchDesigner cannot create a %s" % kind)
            return look(o)
        except HostError:
            raise
        except Exception as e:
            raise HostError("this TouchDesigner cannot create a %s: %s" % (kind, e)) from None
        finally:
            for x in list(pen.children):
                if x.valid:
                    x.destroy()

    # ---- components from files

    def keep(self, sha, data, limits):
        """Remembers a file until a request uses it. One that another request may still wait for never makes room for a new one."""
        now, rest = time.monotonic(), {k: v for k, v in self.files.items() if k != sha}
        age = lambda k: now - self._kept.get(k, -math.inf)  # noqa: E731
        while rest and (len(rest) >= limits["files"] or sum(map(len, rest.values())) + len(data) > limits["files_bytes"]):
            old = max(rest, key=age)
            if age(old) < 600:
                raise HostError("the bridge holds %d files for changes that were not applied yet; send again in ten minutes" % len(rest))
            rest.pop(old)
        self.files, self._kept = dict(rest, **{sha: data}), dict({k: self._kept[k] for k in rest if k in self._kept}, **{sha: now})

    def release(self, sha):
        """The file did what it was kept for, so it may go when the room is needed."""
        self._kept.pop(sha, None)

    def _load(self, up, sha):
        """A new component from a file. This is the only place that loads one."""
        data = self.files.get(sha)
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

    def _start(self, o):
        """Parameters that a file itself sets, so that a later change by a person can be told from them."""
        up = o.parent()
        return {p.name: self.driver(up, p) for p in o.pars("*") if self._holds_value(p) and not self.rests(p)}

    def _holds_value(self, p):
        """Whether a parameter holds something that can be lost. A button does if an expression or a bind presses it."""
        if p.isPulse or p.isMomentary:
            return p.mode != self.modes().CONSTANT
        return p.style not in ("Header", "Sequence") and p.name != VIEW

    def probe_tox(self, sha):
        """Shape of the component in a file, and its public side in the form of a catalog. Tried once per session, inside the bridge."""
        if sha not in self._tox:
            self.main()
            pen = self.bridge.op("probe") or self.bridge.create("baseCOMP", "probe")
            pen.allowCooking = False
            o = self._load(pen, sha)
            try:
                family = lambda x: "" if x is None else x.family  # noqa: E731
                ins, outs = [family(c.inOP) for c in o.inputConnectors], [family(c.outOP) for c in o.outputConnectors]
                about = {
                    "class": o.OPType, "inputs": ins, "outputs": outs,
                    "interface": {
                        "label": str(o.label), "family": o.family, "custom": True, "min_inputs": 0, "max_inputs": len(ins), "outputs": len(outs),
                        "params": {p.name: self._declare(p) for p in o.pars("*") if p.isCustom and p.style != "Header"},
                    },
                }  # fmt: skip
                self._tox[sha] = {"about": about, "shape": self._shape(o)}
            finally:
                for x in list(pen.children):
                    if x.valid:
                        x.destroy()
        return self._tox[sha]

    def _public(self, o, r, users):
        """Custom parameters of a component from a file: kind, whether somebody moved them, who reads them."""
        start, up, out = r["tox"]["start"], o.parent(), {}
        for p in o.customPars:
            if p.style == "Header" or p.name not in r["tox"]["names"]:
                continue
            out[p.name] = {
                "type": self._declare(p)["type"], "style": str(p.style), "moved": self._holds_value(p) and self._moved(up, p, start),
                "used": self._users(users, p.name), "driver": self.driver(up, p),
            }  # fmt: skip
        return out

    @staticmethod
    def _users(users, name):
        return [UNKNOWN] if users is None else sorted(users.get(name, ()))[:5]

    def _moved(self, up, p, start):
        """Whether a parameter holds something else than what the file gave it."""
        return self.driver(up, p) != start[p.name] if p.name in start else not self.rests(p)

    def upgrade_needs(self, scope, name, logical, sha, fields, users, mine):
        """(reason why the component cannot be replaced or None, approvals that it needs). `fields` are those that the program sets, `mine` the
        names of its operators."""
        o = self.child(scope, name)
        r, new = self.record(o), self.probe_tox(sha)["about"]
        x = self._opaque(o, r, None, False)
        x.pop("flags", None)
        if x:
            return "%s cannot be replaced: it has %s" % (name, ", ".join(sorted(x))), []
        if new["class"] != o.OPType:
            return "%s is a %s and the new file holds a %s; give it another :id" % (name, o.OPType, new["class"]), []
        params, needs = new["interface"]["params"], ["state:" + logical]
        up, rows, root = o.parent(), self._public(o, r, users), self.root(scope)
        for p in o.pars("*"):
            n, row = p.name, rows.get(p.name)
            if p.isCustom and row is None:
                continue
            by_hand = self._holds_value(p) and self._moved(up, p, r["tox"]["start"]) and "par." + n not in fields
            how = carries(row if by_hand else dict(row, driver=None), params.get(n)) if row else "yes"
            if how != "yes":
                if by_hand or row["used"]:
                    needs.append(self._loss(how, logical, n))
            elif by_hand and self.driver(up, p)["mode"] not in ("constant", "expression", "bind"):
                return "%s.%s is driven by a channel export, which cannot be carried over to the new version; remove the export first" % (name, n), []
        # Wires of operators that the program does not manage cannot follow to a connector that is gone or has another family.
        for k, c in enumerate(o.outputConnectors):
            for w in c.connections:
                if self._local(root, w.owner) in mine:
                    continue
                if k >= len(new["outputs"]) or c.outOP is not None and new["outputs"][k] not in ("", c.outOP.family):
                    return "%s reads output %d of %s, which the new file does not have" % (w.owner.path, k, name), []
        return None, needs

    @staticmethod
    def _loss(how, logical, name):
        return "%s:%s#%s" % ("delete" if how == "gone" else "reset", logical, name)

    def replace(self, scope, name, handle, text, params, yes, mine):
        """Puts another version of a file in the place of a component. The old one goes last, so until then every failure leaves it as it was.
        `params` are the values of the program, `yes` the approvals, `mine` the names of its operators."""
        old, want = self.child(scope, name, handle), tox(text)
        up, r, root, mode = old.parent(), self.record(old), self.root(scope), self.modes()
        before = {p.name: p for p in old.pars("*")}
        row, wires, moved = self.inputs(up, old), [], []
        new = self._load(up, want["sha256"])
        try:
            if new.OPType != old.OPType:
                raise HostError("%s would become a %s" % (name, new.OPType))
            start, names = self._start(new), [p.name for p in new.customPars]
            new.nodeX, new.nodeY, new.nodeWidth, new.nodeHeight = old.nodeX, old.nodeY, old.nodeWidth, old.nodeHeight
            new.comment, new.color = old.comment or new.comment, old.color
            new.tags = set(new.tags) | set(old.tags)
            if old.dock is not None:
                new.dock = old.dock
            if getattr(old, "expose", None) is not None and new.expose != old.expose:
                new.expose = old.expose
            for s in self._sequences(old):
                q = getattr(new.seq, s)
                q.numBlocks = max(q.numBlocks, getattr(old.seq, s).numBlocks)
            for n, p in before.items():
                if not self._holds_value(p) or not self._moved(up, p, r["tox"]["start"]) or "par." + n in params:
                    continue
                to = new.par[n]
                if p.isCustom:
                    how = carries({"type": self._declare(p)["type"], "style": str(p.style), "driver": self.driver(up, p)}, None if to is None else self._declare(to))
                    if how != "yes":
                        if self._loss(how, r["id"], n) not in yes:
                            raise HostError("%s.%s would be lost, and nobody approved that" % (name, n))
                        continue
                elif to is None:
                    raise HostError("%s.%s cannot be carried over" % (name, n))
                if p.mode == mode.EXPRESSION:
                    to.expr = p.expr
                    to.mode = mode.EXPRESSION
                elif p.mode == mode.BIND:
                    to.bindExpr = p.bindExpr
                    to.mode = mode.BIND
                elif p.mode == mode.CONSTANT:
                    to.val = p.val
                    if to.mode != mode.CONSTANT:
                        to.mode = mode.CONSTANT
                else:
                    raise HostError("%s.%s is driven by an export, which cannot be carried over" % (name, n))
                if self.driver(up, to) != self.driver(up, p):
                    raise HostError("%s.%s does not take %r in the new version" % (name, n, self.driver(up, p)))
            assigned = {k: v for k, v in (r.get("assigned") or {}).items() if k.startswith("@") or new.par[k] is not None}
            self._mark(new, scope, {"id": r["id"], "assigned": assigned, "tox": self._origin(new, text, r["tox"]["class"], start, names)})
            at = self._local(root, new)
            for field, v in params.items():
                self.set_param(scope, at, self.handle(new), field[4:], v)
            for i, w in enumerate(row[:len(new.inputConnectors)]):
                if w is not None:
                    source = up.op(w["src"])
                    end = source.outputConnectors[w["out"]]
                    if self._joins(end, new.inputConnectors[i]):
                        new.inputConnectors[i].connect(end)
            for k, c in enumerate(old.outputConnectors):
                for w in c.connections:
                    if k < len(new.outputConnectors) and self._joins(new.outputConnectors[k], w):
                        moved.append((w.owner, w.index, k))
                    elif self._local(root, w.owner) not in mine:
                        raise HostError("%s reads output %d of %s, which the new version does not have" % (w.owner.path, k, name))
            for o, i, k in moved:
                wires.append((o, i, k))
                o.inputConnectors[i].connect(new.outputConnectors[k])
            for f in SWITCHES:
                have = flag(old, f)
                if have is not None and flag(new, f) != have:
                    setattr(new, f, have)
        except Exception:
            for o, i, k in wires:
                o.inputConnectors[i].connect(old.outputConnectors[k])
            new.destroy()
            raise
        own = name.rpartition("/")[2]
        self.handle(old)
        users = self._referring(old)
        old.destroy()
        new.name = own
        if new.name != own:
            raise HostError("TouchDesigner named the new version of %s %s" % (name, new.name))
        self._bound[(root.path, scope.project, r["id"])] = self.handle(new)
        # Whether TouchDesigner keeps the text of a parameter while the operator is gone is not documented.
        for p, v in users:
            if p.valid and p.mode == mode.CONSTANT and p.val != v:
                p.val = v
        return self.handle(new)

    def _referring(self, o):
        """Operator parameters anywhere in the project that name this operator, with their text."""
        found, stack = [], list(self.td.op("/").children)
        while stack:
            x = stack.pop()
            if x.path in SYSTEM or x.id == o.id:
                continue
            if x.isCOMP and not self._sealed(x):
                stack.extend(x.children)
            up = x.parent().path
            for p in x.pars("*"):
                if not p.isOP or p.mode != self.modes().CONSTANT or p.isDefault:
                    continue
                v = p.val
                if hasattr(v, "path"):
                    v = v.path
                if isinstance(v, str) and any(posixpath.normpath(posixpath.join(up, w)) == o.path for w in v.split()):
                    found.append((p, v))
        return found

    @staticmethod
    def _joins(source, target):
        """Whether two connectors have the same family, as far as they say it."""
        family = lambda c, x: (None if x is None else x.family) if c.owner.isCOMP else c.owner.family  # noqa: E731
        a, b = family(source, source.outOP), family(target, target.inOP)
        return a is None or b is None or a == b

    def _origin(self, o, text, kind, start, names):
        return {"text": text, "class": kind, "start": start, "names": names, "inside": self._inside(o)}

    def probe(self, kind):
        """Shape of a class."""
        if kind not in self._probes:
            self._probes[kind] = self._sample(kind, self._shape)
        return self._probes[kind]

    # ---- classes that no catalog lists, such as plugins

    def classes(self, limit):
        """Names of all operator classes by family, and the custom ones that the project uses."""
        self.main()
        families = {f: sorted(getattr(t, "__name__", str(t)) for t in types) for f, types in self.td.families.items()}
        stack, seen, used = list(self.td.op("/").children), 0, set()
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

    def _declare(self, p):
        """A parameter as a catalog describes it."""
        style = str(p.style)
        if p.isToggle:
            kind = "ParToggle"
        elif p.isPulse or p.isMomentary:
            kind = "ParPulse" if p.isPulse else "ParMomentary"
        elif p.isOP:
            kind = "Par" + style if style in ("CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP") else "ParOP"
        elif p.isMenu:
            kind = "ParMenu" if style == "Menu" else "ParStrMenu"
        elif p.isNumber or p.isFloat or p.isInt:
            kind = "ParInt" if p.isInt else "ParFloat"
        elif p.isString:
            kind = "Par" + style if style in ("File", "FileSave", "Folder") else "ParStr"
        else:
            kind = "ParPython"
        v = {"type": kind, "label": str(p.label), "page": str(getattr(p.page, "name", p.page) or ""), "style": style}
        if p.isMenu:
            v["menu"] = [str(n) for n in p.menuNames or []]
        plain = lambda x: x if isinstance(x, (bool, int, str)) or isinstance(x, float) and math.isfinite(x) else None  # noqa: E731
        v["default"] = plain(p.default)
        if kind in ("ParInt", "ParFloat"):
            v["range"] = [plain(p.min) if p.clampMin else None, plain(p.max) if p.clampMax else None]
        return v

    def describe(self, kind):
        def look(o):
            return {
                "label": str(o.label), "family": o.family, "custom": bool(o.isCustom), "min_inputs": o.minInputs, "max_inputs": o.maxInputs,
                "outputs": len(o.outputConnectors), "params": {p.name: self._declare(p) for p in o.pars("*") if p.style != "Header"},
            }  # fmt: skip

        return self._sample(kind, look)

    # ---- writing

    def child(self, scope, name, handle=None):
        """The operator itself. Stays inside this call; the caller must not keep it."""
        root = self.root(scope)
        if name == ROOT and root is not None:
            if handle is not None and self.handle(root) != handle:
                raise HostError("%s is another object now" % root.path)
            return root
        o = root.op(name) if root is not None else None
        if o is None or o.path != root.path + "/" + name:
            raise HostError("%s is gone" % name)
        if handle is not None and self.handle(o) != handle:
            raise HostError("%s is another object now" % name)
        return o

    def create(self, scope, kind, name, logical, position, empty=False, file=None):
        root = self.root(scope)
        if name == ROOT:
            self._mark(root, scope, {"id": logical})
            return self.handle(root)
        if root.op(name) is not None:
            raise HostError("the name %s is taken" % name)
        up, _, own = name.rpartition("/")
        home = self.child(scope, up) if up else root
        if file:
            o, base = self._load(home, tox(file)["sha256"]), tox(file)["base"]
        else:
            o, base = home.create(kind, own), kind
        if o.name != own and o.OPType == base:
            # Observed in build 2025.33230: a new Button COMP gets another name than the one that was asked for.
            o.name = own
        if o.name != own or o.OPType != base:
            got = "%s %s" % (o.OPType, o.name)
            o.destroy()
            raise HostError("asked for %s %s, TouchDesigner made %s" % (kind, name, got))
        o.nodeX, o.nodeY = position
        if empty:
            self._clear(o, list(o.children))
        more = {"kids": self._inside(o)} if o.isCOMP else {}
        if file:
            more = {"tox": self._origin(o, file, kind, self._start(o), [p.name for p in o.customPars])}
        if o.isCOMP and logical.endswith(INSIDE) and o.children:
            more["made"] = {c.name: self._state(c) for c in o.children}
            more["who"] = {c.name: [self.handle(c), self._who(c)] for c in o.children}
        self._mark(o, scope, dict(more, id=logical))
        if empty:
            self._assign(o, INITIAL, True)
        self._bound[(root.path, scope.project, logical)] = self.handle(o)
        return self.handle(o)

    @staticmethod
    def _clear(o, kids):
        for c in kids:
            # One may have gone with another one that it was docked at.
            if c.valid:
                c.destroy()
        if any(c.valid for c in kids):
            raise HostError("%s still holds what TouchDesigner put there" % o.path)

    def _empty(self, o):
        """Removes what TouchDesigner put into a component of the program. The plan was checked before; this looks again."""
        found = self._factory(o)
        bad = sorted(n for n, how in found.items() if how != "untouched")
        if bad:
            raise HostError("%s may be the work of a person and is not removed" % bad[0])
        self._clear(o, [c for c in o.children if c.name in found])
        r = self.record(o)
        r.update(made={}, who={}, kids=self._inside(o))
        o.store(KEY, r)
        self._assign(o, INITIAL, True)

    def switch(self, scope, name, handle, flag, value):
        """Moves one switch."""
        o = self.child(scope, name, handle)
        if flag not in SWITCHES:
            raise HostError("there is no switch %s" % flag)
        if bool(getattr(o, flag)) != value:
            setattr(o, flag, value)
        if bool(getattr(o, flag)) != value:
            raise HostError("%s: the flag %s does not become %s" % (name, flag, value))

    def manage(self, scope, name, handle, flags):
        """Records which switches the program names now. The others belong to the person."""
        o = self.child(scope, name, handle)
        for f in SWITCHES:
            self._assign(o, FLAG + f, True if f in flags and f not in PERSONAL else None)

    def _assign(self, o, name, value):
        r = self.record(o)
        assigned = dict(r.get("assigned") or {})
        if value is None:
            assigned.pop(name, None)
        else:
            assigned[name] = value
        if assigned != r.get("assigned"):
            r["assigned"] = assigned
            o.store(KEY, r)

    @staticmethod
    def _controls(o, names):
        """How the controls look now, without their positions."""
        mine = {p.name: p for p in o.customPars}
        plain = lambda x: x if isinstance(x, (bool, int, float, str)) else "" if x is None else str(x)  # noqa: E731
        rows = []
        for n in names:
            p = mine.get(n)
            if p is None:
                continue
            number = p.isNumber and not (p.isPulse or p.isMomentary or p.isToggle or p.isMenu)
            more = [p.normMin, p.normMax, bool(p.clampMin), bool(p.clampMax)] if number else list(p.menuNames or []) if p.isMenu else []
            rows.append([n, str(p.style), str(p.label), "" if p.isPulse or p.style == "Header" else plain(p.default), more, str(p.page.name), str(p.help or ""),
                         str(p.enableExpr or ""), bool(p.startSection), bool(p.readOnly)])  # fmt: skip
        return rows

    @staticmethod
    def _group(o, p):
        """Names of the parameters that TouchDesigner keeps together with `p`, such as the three numbers of a color."""
        if reads(p.style) not in ("XYZW", "UVW", "RGBA", "WH"):
            return [p.name]
        return [x.name for x in o.customPars if x.style == p.style and x.name[:-1] == p.name[:-1]]

    def _survives(self, p, k, i):
        """Whether what the parameter holds now is still possible for part `i` of the control `k`."""
        kind, mode = k["kind"], self.modes()
        if p.mode == mode.EXPORT:
            return reads(p.style) == reads(style(k))
        if p.mode != mode.CONSTANT or kind in ("pulse", "momentary", "header"):
            return True
        v, number = p.val, (p.isNumber or p.isFloat or p.isInt) and not p.isToggle and not p.isMenu
        if kind in ("float", "int") or isinstance(k.get("default"), list):
            low, high, above, below = limits(k)
            inside = number and (not above or v >= low - 1e-6 * max(1.0, abs(low))) and (not below or v <= high + 1e-6 * max(1.0, abs(high)))
            return number and inside and (kind != "int" or float(v).is_integer())
        if kind == "toggle":
            return bool(p.isToggle)
        if kind == "pick":
            return bool(p.isOP)
        if number or p.isToggle or p.isOP:
            return False
        return kind != "choice" or v in k["choices"]

    def _facts(self, o, name, rows, users):
        """Facts about every custom parameter of the component that exists or is wanted."""
        known = (self.record(o) or {}).get("controls") or {}
        old, taken = known.get("names", []), known.get("adopted")
        want = {n: (k, i) for k in rows for i, n in enumerate(parts(k))}
        have, out = {p.name: p for p in o.customPars}, {}
        for n in list(dict.fromkeys([*have, *want])):
            p, (k, i) = have.get(n), want.get(n, (None, 0))
            # Earlier versions took parameters of the root over without a note, so there nobody knows who made one.
            mine = n in old and n not in (taken or {}) and not (taken is None and name == ROOT)
            f = {"exists": p is not None, "origin": "program" if mine else "adopted" if n in old else "person", "wanted": k is not None}
            f["fits"] = p is not None and k is not None and reads(p.style) == reads(style(k)) and sorted(self._group(o, p)) == sorted(parts(k))
            f["survives"] = p is not None and k is not None and bool(self._survives(p, k, i))
            f["moved"] = p is not None and self._holds_value(p) and not self.rests(p)
            f["exported"] = p is not None and p.mode == self.modes().EXPORT
            f["used"] = self._users(users, n)
            out[n] = f
        # A control with several numbers is one thing: some of its parts alone cannot be taken over.
        for k in rows:
            group = [out[n] for n in parts(k)]
            if any(f["exists"] and f["origin"] != "program" for f in group) and not all(f["exists"] and f["fits"] for f in group):
                for f in group:
                    if f["exists"] and f["origin"] != "program":
                        f["fits"] = False
        return out

    def ownership(self, scope, name, text, users):
        """Facts for the list `text` (or None) of the component `name`. Changes nothing. A component that does not exist has none."""
        root = self.root(scope)
        o = root if name == ROOT else root and root.op(name)
        return {} if o is None else self._facts(o, name, controls(text) if text is not None else [], users)

    @staticmethod
    def _refusal(where, n, f):
        if f["exported"] and f["origin"] == "program":
            return "%s.%s is driven by a channel export, which would be lost because the parameter has to be made again; switch the export off first" % (where, n)
        return "%s has a parameter %s already, which was made by hand and has another kind" % (where, n)

    def control_needs(self, scope, name, logical, text, users):
        """(reason why the list is impossible or None, approvals that it needs)."""
        needs = []
        for n, f in self.ownership(scope, name, text, users).items():
            what, asks = fate(f)
            if what == "refuse":
                return self._refusal(scope.root if name == ROOT else name, n, f), []
            if asks:
                needs.append(approval(what, logical, n))
        return None, needs

    def _look(self, p):
        """How a parameter looks, to give it back later."""
        plain = lambda x: x if isinstance(x, (bool, int, float, str)) else "" if x is None else str(x)  # noqa: E731
        v = {k: plain(getattr(p, k, None)) for k in LOOK}
        v["page"] = p.page.name
        if p.isMenu:
            v["menuNames"], v["menuLabels"] = list(p.menuNames or []), list(p.menuLabels or p.menuNames or [])
        return v

    def _give_back(self, o, p, v):
        """Brings back what an adopted parameter looked like. Its value stays."""
        if p.page.name != v["page"]:
            p.page = next((x for x in o.customPages if x.name == v["page"]), None) or o.appendCustomPage(v["page"])
        for k in (*LOOK, "menuNames", "menuLabels"):
            if k in v and (k in ("label", "help", "enableExpr", "startSection", "readOnly", "default") or k.startswith("menu") or p.isNumber):
                if getattr(p, k, None) != v[k]:
                    setattr(p, k, v[k])

    def _set_controls(self, o, text, name):
        """Brings the controls of a component to the list. One that was moved keeps its position, others follow the new start value.
        What needs a yes was approved before; see `control_needs`."""
        known = self.record(o).get("controls") or {}
        rows = controls(text) if text is not None else []
        facts = self._facts(o, name, rows, {})
        fates = {n: fate(f)[0] for n, f in facts.items()}
        bad = [n for n, x in fates.items() if x == "refuse"]
        if bad:
            raise HostError(self._refusal(o.path, bad[0], facts[bad[0]]))
        want = {n: style(k) for k in rows for n in parts(k)}
        have = lambda: {p.name: p for p in o.customPars}  # noqa: E731
        mode, saved, adopted = self.modes(), {}, dict(known.get("adopted") or {})
        for n, p in have().items():
            if fates[n] == "adopt" or n in known.get("names", []) and n not in adopted and "adopted" not in known and name == ROOT and fates[n] != "release":
                adopted[n] = self._look(p)
            elif fates[n] == "release":
                self._give_back(o, p, adopted.pop(n, None) or self._look(p))
            elif fates[n] == "remake" and not self.rests(p):
                saved[n] = (p.mode, p.val, p.expr, p.bindExpr)
        for n in [n for n, x in fates.items() if x in ("remove", "remake")]:
            p = have().get(n)
            if p is not None:
                p.destroy()
        wanted = list(dict.fromkeys(k.get("page", PAGE) for k in rows))
        pages = {x.name: x for x in o.customPages}
        made = [n for n in known.get("pages", [PAGE]) if n in pages]
        for n in wanted:
            if n not in pages:
                pages[n] = o.appendCustomPage(n)
                made.append(n)
        for k in rows:
            page = pages[k.get("page", PAGE)]
            fresh = any(n not in have() for n in parts(k))
            if fresh:
                getattr(page, "append" + style(k))(k["name"], label=k["label"])
            now = have()
            for i, n in enumerate(parts(k)):
                p = now.get(n)
                if p is None or reads(p.style) != reads(style(k)):
                    raise HostError("TouchDesigner did not make the parameter %s as %s%s" % (n, style(k), "" if p is None else ", but as " + p.style))
                self._set_control(p, k, i, fresh or fates[n] == "reset", page)
                if n in saved:
                    self._restore(p, k, i, saved[n])
        for n in wanted:
            here = [p.name for p in pages[n].pars]
            order = [x for k in rows if k.get("page", PAGE) == n for x in parts(k)]
            if [x for x in here if x in want] != order:
                pages[n].sort(*[k["name"] for k in rows if k.get("page", PAGE) == n], *[x for x in here if x not in want])
        for x in list(o.customPages):
            if x.name in made and x.name not in wanted and not x.pars:
                x.destroy()
        now = [x.name for x in o.customPages]
        if [n for n in now if n in wanted] != wanted:
            o.sortCustomPages(*wanted, *[n for n in now if n not in wanted])
        r = self.record(o)
        r.pop("controls", None)
        if rows:
            r["controls"] = {"text": text, "names": list(want), "pages": [n for n in made if n in {x.name for x in o.customPages}], "adopted": adopted,
                             "seen": self._controls(o, list(want))}  # fmt: skip
        o.store(KEY, r)

    def _restore(self, p, k, i, was):
        """Gives a parameter that had to be made again what it held before, if its new kind can hold that."""
        how, value, expr, bound = was
        mode = self.modes()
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
            if not self._survives(p, k, i) or type(value) is not bool and p.val != value and not _close(value, p.val) and not isinstance(value, str):
                p.val = start

    def _set_control(self, p, k, i, fresh, page):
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
        rests = p.mode == self.modes().CONSTANT and (p.isDefault or p.val == p.default)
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

    def set_param(self, scope, name, handle, param, driver):
        o = self.child(scope, name, handle)
        if param == CONTROLS:
            self._set_controls(o, driver["value"] if driver["mode"] == "constant" else None, name)
            return driver
        if param == INITIAL:
            self._empty(o)
            return driver
        if param == TOX:
            # The same file under another path. Another file goes through `replace`.
            r = self.record(o)
            if tox(r["tox"]["text"])["sha256"] != tox(driver["value"])["sha256"]:
                raise HostError("%s cannot get another file in place" % name)
            r["tox"] = dict(r["tox"], text=driver["value"])
            o.store(KEY, r)
            return driver
        if param.startswith(FLAG):
            self.switch(scope, name, handle, param[len(FLAG):], driver["value"])
            return driver
        later = block(self._sequences(o), param)
        # TouchDesigner answers for parameters of blocks that do not exist yet, so the blocks are counted.
        if later and getattr(o.seq, later[0]).numBlocks <= later[1]:
            if driver["mode"] == "default":
                self._assign(o, param, None)
                return driver
            self._grow(o, later)
        p, mode = o.par[param], self.modes()
        if p is None:
            raise HostError("%s has no parameter %s" % (name, param))
        note = True
        if driver["mode"] == "default":
            p.reset()
            note = None
        elif driver["mode"] == "expression":
            p.expr = driver["expr"]
            p.mode = mode.EXPRESSION
        elif driver["mode"] == "bind":
            p.bindExpr = driver["expr"]
            p.mode = mode.BIND
        elif driver["mode"] == "constant":
            want = driver["value"]
            p.val = self._outward(self.root(scope), o, want) if p.isOP and isinstance(want, str) else want
            if p.mode != mode.CONSTANT:
                p.mode = mode.CONSTANT
            got = p.val
            if isinstance(got, float) and isinstance(want, (int, float)) and got != want and _close(want, got):
                note = [want, got]
        else:
            raise HostError("cannot write the mode %s" % driver["mode"])
        self._assign(o, param, note)
        if driver["mode"] == "default":
            if not p.isDefault and not self.rests(p):
                raise HostError("%s.%s did not return to its default" % (name, param))
            self._shrink(o, param)
            return driver
        got = self.driver(self.root(scope), p, self.record(o)["assigned"])
        if got["mode"] != driver["mode"] or got != driver and not (driver["mode"] == "constant" and got["value"] == driver["value"]):
            raise HostError("%s.%s reads back as %r instead of %r" % (name, param, got, driver))
        return got

    def set_inputs(self, scope, name, handle, want):
        """Brings all input slots of one operator to `want`, changing only the slots that differ."""
        if name == ROOT:
            return []
        o, root = self.child(scope, name, handle), self.root(scope)
        while want and want[-1] is None:
            want = want[:-1]

        def outlet(w):
            s = self.child(scope, w["src"])
            if w["out"] >= len(s.outputConnectors):
                raise HostError("%s has no output %d" % (w["src"], w["out"]))
            return s.outputConnectors[w["out"]]

        def read():
            return self.inputs(root, o)

        def surplus(have):
            return [i for i, w in enumerate(have) if w is not None and (i >= len(want) or want[i] is None)]

        def connect():
            for i, w in enumerate(want):
                have = read()
                if w is not None and (i >= len(have) or have[i] != w) and i < len(o.inputConnectors):
                    o.inputConnectors[i].connect(outlet(w))

        # Operators with any number of inputs close gaps on their own, so the slots are read again after every step.
        have = read()
        while surplus(have):
            before = have
            for i in reversed(surplus(have)):
                if i < len(o.inputConnectors):
                    o.inputConnectors[i].disconnect()
                    have = read()
                    if have != before:
                        break
            if have == before:
                break
        connect()
        if read() != want and all(w is None or w["out"] == 0 for w in want):
            ops = [None if w is None else self.child(scope, w["src"]) for w in want]
            for row in (ops, ops + [None] * (len(read()) - len(ops))):
                if read() != want:
                    o.setInputs(row)
        if read() != want:
            o.setInputs([])
            connect()
        got = read()
        if got != want:
            raise HostError("the inputs of %s read back as %r instead of %r" % (name, got, want))
        return got

    def set_text(self, scope, name, handle, text):
        o = self.child(scope, name, handle)
        o.text = text
        if self.td.passive(o).text != text:
            raise HostError("the text of %s reads back differently" % name)

    def rename(self, scope, name, handle, after):
        o = self.child(scope, name, handle)
        if self.root(scope).op(after) is not None:
            raise HostError("the name %s is taken" % after)
        own = after.rpartition("/")[2]
        o.name = own
        if o.name != own:
            raise HostError("TouchDesigner named the operator %s instead of %s" % (o.name, after))

    def delete(self, scope, name, handle):
        o = self.child(scope, name, handle)
        if name == ROOT:
            self._set_controls(o, None, name)
            self.unmark(o, scope)
            return
        logical = (self.record(o) or {}).get("id")
        if o.isCOMP and (logical or "").endswith(INSIDE):
            known = self._factory(o)
            left = [c.name for c in o.children if known.get(c.name) != "untouched"] + self.notes_of_people(scope, name)
            if left:
                raise HostError("%s still has contents: %s" % (name, ", ".join(sorted(left)[:5])))
        self.handle(o)
        o.destroy()
        if self.root(scope).op(name) is not None:
            raise HostError("%s still exists" % name)
        self._bound.pop((scope.root, scope.project, logical), None)

    # ---- adoption, only from the local console

    def adopt(self, scope, name, logical):
        o = self.child(scope, name)
        if self.record(o) is not None or any(t.startswith("tdl:") for t in o.tags):
            raise HostError("%s already carries an owner" % name)
        # Its present values become explicit, so that they read back even where they equal a default.
        self._mark(o, scope, {"id": logical, "adopted": True})
        return self.handle(o)

    # ---- order in the network editor

    def arrange(self, scope, positions, notes):
        """Moves managed operators and brings the notes of this project to the given set. Other operators and notes stay."""
        root = self.root(scope)
        found, good, _, open_ = self._all(root, scope)
        homes = dict({"": root}, **open_)
        moved = 0
        for name, o in found.items():
            at = positions.get(name) if o.id in good else None
            if at is not None and [o.nodeX, o.nodeY] != at:
                o.nodeX, o.nodeY = at
                moved += 1
        mine = {}
        wanted = {(n.get("in", ""), n["key"]) for n in notes}
        for home, o in [(h, x) for h, c in homes.items() for x in c.ops("*", includeUtility=True)]:
            r = self.record(o)
            if o.OPType == "annotateCOMP" and r is not None and r.get("project") == scope.project and isinstance(r.get("note"), str):
                if r["note"] in mine or (home, r["note"]) not in wanted:
                    o.destroy()
                else:
                    mine[r["note"]] = o
        for n in notes:
            o = mine.get(n["key"])
            if o is None:
                home = homes.get(n.get("in", ""))
                if home is None:
                    raise HostError("there is no component %s for a note" % n["in"])
                o = home.create("annotateCOMP", "note_" + re.sub(r"\W", "_", n["key"]))
                o.store(KEY, {"v": 1, "project": scope.project, "note": n["key"]})
                # A utility operator is not part of the network that plans describe.
                o.utility = True
                if any(x.id == o.id for x in home.children):
                    o.destroy()
                    raise HostError("notes cannot be kept apart from the network in this TouchDesigner")
            left, bottom, width, height = n["box"]
            o.nodeX, o.nodeY, o.nodeWidth, o.nodeHeight = left, bottom, width, height
            r, g, b = n["color"]
            for k, v in (
                ("Mode", "annotate"), ("Titletext", n["title"]), ("Bodytext", n["text"]), ("Titleheight", 40), ("Bodyfontsize", 16), ("Bodywordwrap", True),
                ("Backcolorr", r), ("Backcolorg", g), ("Backcolorb", b),
            ):  # fmt: skip
                p = o.par[k]
                if p is not None and p.val != v:
                    p.val = v
        return {"moved": moved, "notes": len(notes)}

    # ---- observation on request

    def look(self, scope, name, samples, cook, preview):
        o = self.child(scope, name)
        if cook:
            o.cook(force=True)
        v = {
            "name": name,
            "class": ((self.record(o) or {}).get("tox") or {}).get("class", o.OPType),
            "handle": self.handle(o),
            "errors": str(o.errors() or "")[:4000],
            "warnings": str(o.warnings() or "")[:4000],
            "cook": {"total": o.totalCooks, "frame": o.cookAbsFrame, "cpu_ms": o.cpuCookTime, "forced": bool(cook)},
        }
        made = ((self.record(o) or {}).get("controls") or {}).get("names", ()) if o.isCOMP else ()
        if made:
            # Where the controls stand now, which no plan ever compares.
            v["controls"] = {p.name: self.driver(self.root(scope), p) for p in o.customPars if p.name in made and not (p.isPulse or p.isMomentary or p.style == "Header")}
        # Operators with shaders say here which line is wrong. Their warning only says that something is.
        compiled = getattr(o, "compileResult", None)
        if compiled and (v["errors"] or v["warnings"]):
            v["compile"] = str(compiled)[:4000]
        q = self.td.passive(o)
        if o.isCHOP and samples:
            n = min(q.numSamples, samples)
            v["channels"] = [
                {"name": c.name, "values": [x if math.isfinite(x) else None for x in (float(c[i]) for i in range(n))]} for c in q.chans()[:32]
            ]
            v["samples"], v["rate"] = q.numSamples, q.rate
        if o.isTOP:
            v["size"] = [q.width, q.height]
            if preview:
                if q.width * q.height > 1280 * 720:
                    v["preview_unsupported"] = "the image is larger than 1280x720; add a smaller operator and look at that"
                else:
                    data = bytes(o.saveByteArray(".jpg", quality=0.7))
                    if len(data) > 1 << 20:
                        v["preview_unsupported"] = "the encoded image is larger than 1 MiB"
                    else:
                        import base64

                        v["preview_jpeg_base64"] = base64.b64encode(data).decode("ascii")
        elif preview:
            v["preview_unsupported"] = "only image operators have a preview"
        return v
