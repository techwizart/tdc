"""The only module that touches TouchDesigner objects. Every method runs on the main thread and returns plain data.

API facts used here come from the offline help and the TDI stubs of build 2025.33550. They were not observed.
"""
import fnmatch
import json
import math
import posixpath
import re
import struct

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


def _close(a, b):
    """True when `b` is `a` after storage as a single precision number."""
    try:
        return math.isfinite(b) and struct.unpack("f", struct.pack("f", a))[0] == struct.unpack("f", struct.pack("f", b))[0]
    except (OverflowError, struct.error, TypeError):
        return False


class Host:
    def __init__(self, td, bridge, session):
        self.td, self.bridge, self.session = td, bridge, session
        self._seen, self._bound, self._probes, self._modes = {}, {}, {}, None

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
        up = o.parent().path
        if up == root.path or not NAMES.fullmatch(text):
            return text
        path = posixpath.normpath(up + "/" + text)
        return path[len(root.path) + 1:] if path.startswith(root.path + "/") else text

    @staticmethod
    def _outward(root, o, name):
        """Inverse of `_inward`: TouchDesigner reads the parameter from the network that holds `o`."""
        up = o.parent().path
        if up == root.path or not NAMES.fullmatch(name) or name.startswith("."):
            return name
        return posixpath.relpath(root.path + "/" + name, up)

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

    def _opaque(self, o, r, doubt, listed):
        x = {}
        flags = [f for f in ("bypass", "lock") if getattr(o, f)]
        if flags:
            x["flags"] = flags
        if doubt:
            x["claim"] = doubt
        if o.docked:
            x["docked"] = sorted(d.name for d in o.docked)
        if o.replicator is not None:
            x["replicator"] = o.replicator.path
        if o.isCOMP:
            if o.children and not listed:
                known = None
                if r is not None and not r.get("adopted"):
                    known = r.get("kids") or self.probe(o.OPType)["inside"]
                if self._inside(o) != known:
                    x["children"] = o.numChildrenRecursive
            if o.isPrivate:
                x["private"] = True
            made = ((r or {}).get("controls") or {}).get("names", ())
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
        v = {
            "name": name,
            "class": o.OPType,
            "handle": self.handle(o),
            "owner": scope.tag if logical else None,
            "logical_id": logical,
            "inputs": self.inputs(root, o),
            "params": params,
            "defaults_observed": True,
            "content": self.td.passive(o).text if o.OPType == "textDAT" else None,
            "position": [o.nodeX, o.nodeY],
        }
        x = self._opaque(o, r, doubt, listed)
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
        """Static uses of each operator from outside the managed set: (wires, references), or None when unknown.

        Follows wires, operator parameters, quoted paths in expressions and paths in code DATs. A path that a
        script assembles at run time cannot be seen.
        """
        root = self.root(scope)
        names = list(self._all(root, scope)[0])
        wires, refs = {n: set() for n in names}, {n: set() for n in names}
        mine = self.bridge.path if self.bridge is not None and self.bridge.valid else None
        stack, seen, base = list(self.td.op("/").children), 0, root.path + "/"
        while stack:
            o = stack.pop()
            if o.path in SYSTEM or o.path == mine:
                continue
            seen += 1
            if seen > limit:
                return None
            if o.isCOMP:
                stack.extend(o.children)
            me = o.path[len(base):] if o.path.startswith(base) else None
            # What TouchDesigner docks at an operator of the program comes and goes with it.
            if me in owned or o.dock is not None and self._local(root, o.dock) in owned:
                continue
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
        return wires, refs

    def _mentions(self, o, root, names):
        base = o.parent().path if o.parent() is not None else "/"
        hits, mode = set(), self.modes()
        for p in o.pars("*"):
            if p.mode == mode.CONSTANT:
                if p.isDefault or not (p.isOP or p.isString):
                    continue
                v = p.val
                for t in ([v.path] if hasattr(v, "path") else str(v or "").split()):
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

    def create(self, scope, kind, name, logical, position):
        root = self.root(scope)
        if name == ROOT:
            self._mark(root, scope, {"id": logical})
            return self.handle(root)
        if root.op(name) is not None:
            raise HostError("the name %s is taken" % name)
        up, _, own = name.rpartition("/")
        o = (self.child(scope, up) if up else root).create(kind, own)
        if o.name != own or o.OPType != kind:
            got = "%s %s" % (o.OPType, o.name)
            o.destroy()
            raise HostError("asked for %s %s, TouchDesigner made %s" % (kind, name, got))
        o.nodeX, o.nodeY = position
        self._mark(o, scope, {"id": logical, "kids": self._inside(o)} if o.isCOMP else {"id": logical})
        self._bound[(root.path, scope.project, logical)] = self.handle(o)
        return self.handle(o)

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

    def controls_problem(self, scope, name, rows):
        """Why the component cannot get these controls, or None. The root takes over parameters that were made by hand if their kind fits."""
        o = self.root(scope) if name == ROOT else self.root(scope) and self.root(scope).op(name)
        if o is None:
            return None
        old = ((self.record(o) or {}).get("controls") or {}).get("names", [])
        for p in o.customPars:
            for k in rows:
                if p.name in parts(k) and p.name not in old and (name != ROOT or reads(p.style) != reads(style(k))):
                    return "%s has a parameter %s (%s) already, which was made by hand" % (o.path, p.name, p.style)
        return None

    def _set_controls(self, o, text, adopt):
        """Brings the controls of a component to the list. One that was moved keeps its position, others follow the new start value."""
        known = self.record(o).get("controls") or {}
        old, rows = known.get("names", []), controls(text) if text is not None else []
        want = {n: style(k) for k in rows for n in parts(k)}
        have = lambda: {p.name: p for p in o.customPars}  # noqa: E731
        mine = have()
        foreign = sorted(n for n in want if n in mine and n not in old and not (adopt and reads(mine[n].style) == reads(want[n])))
        if foreign:
            raise HostError("%s has a parameter %s already, which was made by hand" % (o.path, foreign[0]))
        before = {n: style(k) for k in (controls(known["text"]) if known else []) for n in parts(k)}
        for n in old:
            p = mine.get(n)
            if p is not None and p.valid and (n not in want or before.get(n) != want[n] or reads(p.style) != reads(want[n])):
                p.destroy()
        wanted = list(dict.fromkeys(k.get("page", PAGE) for k in rows))
        pages = {x.name: x for x in o.customPages}
        for n in wanted:
            if n not in pages:
                pages[n] = o.appendCustomPage(n)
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
                self._set_control(p, k, i, fresh, page)
        for n in wanted:
            here = [p.name for p in pages[n].pars]
            order = [x for k in rows if k.get("page", PAGE) == n for x in parts(k)]
            if [x for x in here if x in want] != order:
                pages[n].sort(*[k["name"] for k in rows if k.get("page", PAGE) == n], *[x for x in here if x not in want])
        for x in list(o.customPages):
            if x.name in known.get("pages", [PAGE]) and x.name not in wanted and not x.pars:
                x.destroy()
        now = [x.name for x in o.customPages]
        if [n for n in now if n in wanted] != wanted:
            o.sortCustomPages(*wanted, *[n for n in now if n not in wanted])
        r = self.record(o)
        r.pop("controls", None)
        if rows:
            r["controls"] = {"text": text, "names": list(want), "pages": wanted, "seen": self._controls(o, list(want))}
        o.store(KEY, r)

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
            p.min = p.normMin = k.get("min", min(0.0, *k["default"]) if isinstance(k["default"], list) else 0.0)
            p.max = p.normMax = k.get("max", max(1.0, *k["default"]) if isinstance(k["default"], list) else 1.0)
            p.clampMin, p.clampMax = k.get("clamp", "min" in k), k.get("clamp", "max" in k)
        p.default = start
        if fresh or rests:
            p.val = start

    def set_param(self, scope, name, handle, param, driver):
        o = self.child(scope, name, handle)
        if param == CONTROLS:
            self._set_controls(o, driver["value"] if driver["mode"] == "constant" else None, name == ROOT)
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
            self._set_controls(o, None, True)
            self.unmark(o, scope)
            return
        logical = (self.record(o) or {}).get("id")
        if o.isCOMP and (logical or "").endswith(INSIDE) and o.children:
            raise HostError("%s still has contents" % name)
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
            "class": o.OPType,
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
