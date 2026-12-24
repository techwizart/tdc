"""The only module that touches TouchDesigner objects. Every method runs on the main thread and returns plain data.

API facts used here come from the offline help and the TDI stubs of build 2025.33550. They were not observed.
"""
import fnmatch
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
QUOTED = re.compile(r"""['"]([^'"]{1,300})['"]""")
WILD = re.compile(r"[*?\[^|]")


class HostError(RuntimeError):
    """TouchDesigner did not do what was asked."""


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
            if o.customPars:
                x["custom_parameters"] = len(o.customPars)
            wires = [w.owner.path for c in o.inputCOMPConnectors + o.outputCOMPConnectors for w in c.connections]
            if wires:
                x["component_wires"] = sorted(wires)
        return x

    def object(self, root, name, o, scope, logical, doubt, listed):
        r = self.record(o) if logical else None
        assigned = (r or {}).get("assigned") or {}
        params = {}
        for p in o.pars("*"):
            if p.isPulse or p.isMomentary or p.style in ("Header",):
                continue
            if p.mode == self.modes().CONSTANT and p.isDefault and p.name not in assigned:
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

    def children(self, scope, limit):
        """All operators of the root, plus the names of utility nodes, which are not described further."""
        root = self.root(scope)
        kids, good, doubt, open_ = self._all(root, scope)
        if len(kids) > limit:
            raise HostError("%s holds %d operators, the limit is %d" % (root.path, len(kids), limit))
        rows = [self.object(root, n, o, scope, good.get(o.id), doubt.get(o.id), n in open_) for n, o in kids.items()]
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
            if me in owned:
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

    def _shape(self, o):
        return {
            "params": {p.name: self._param(p) for p in o.pars("*")},
            "family": o.family,
            "max_inputs": o.maxInputs if not o.isCOMP else len(o.inputConnectors),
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
        o = root.op(name) if root is not None else None
        if o is None or o.path != root.path + "/" + name:
            raise HostError("%s is gone" % name)
        if handle is not None and self.handle(o) != handle:
            raise HostError("%s is another object now" % name)
        return o

    def create(self, scope, kind, name, logical, position):
        root = self.root(scope)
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

    def set_param(self, scope, name, handle, param, driver):
        o = self.child(scope, name, handle)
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
            if not p.isDefault:
                raise HostError("%s.%s did not return to its default" % (name, param))
            return driver
        got = self.driver(self.root(scope), p, self.record(o)["assigned"])
        if got["mode"] != driver["mode"] or got != driver and not (driver["mode"] == "constant" and got["value"] == driver["value"]):
            raise HostError("%s.%s reads back as %r instead of %r" % (name, param, got, driver))
        return got

    def set_inputs(self, scope, name, handle, want):
        """Brings all input slots of one operator to `want`, changing only the slots that differ."""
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
