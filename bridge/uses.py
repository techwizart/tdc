"""Who uses an operator or a control: wires, operator parameters, and names in expressions and code."""
import fnmatch
import posixpath
import re

from . import reading
from .rules import SYSTEM

QUOTED = re.compile(r"""['"]([^'"]{1,300})['"]""")
# DATs whose text may be code.
CODE = re.compile(r"text|execute|script|table")
WILD = re.compile(r"[*?\[^|]")
# A control named in code: `op('box').par.Speed`, `me.par['Speed']`.
READS = re.compile(r"""\.pars?(?:\.|\[\s*['"]|\(\s*['"])([A-Z][a-z0-9]*)""", re.ASCII)


def everywhere(host, skip):
    """Operators of the whole project, without those of TouchDesigner, the paths in `skip`, and what is inside a component from a file."""
    stack = list(host.td.op("/").children)
    while stack:
        o = stack.pop()
        if o.path in SYSTEM or o.path in skip:
            continue
        if o.isCOMP and not sealed(host, o):
            stack.extend(o.children)
        yield o


def consumers(host, scope, owned, limit):
    """Static uses of each operator from outside the managed set: (wires, references, controls by parameter name), or None when unknown.

    Follows wires, operator parameters, quoted paths in expressions and paths in code DATs. A path that a
    script assembles at run time cannot be seen.
    """
    root = host.root(scope)
    names = list(host.operators(root, scope)[0])
    wires, refs, named = {n: set() for n in names}, {n: set() for n in names}, {}
    listed = any((host.record(x) or {}).keys() & {"controls", "tox"} for x in [root, *(root.op(n) for n in names)] if x is not None and x.isCOMP)
    mine = [host.bridge.path] if host.bridge is not None and host.bridge.valid else []
    base = root.path + "/"
    for seen, o in enumerate(everywhere(host, mine), 1):
        if seen > limit:
            return None
        me = o.path[len(base):] if o.path.startswith(base) else None
        # What TouchDesigner docks at an operator of the program comes and goes with it.
        if me in owned or o.dock is not None and reading.local(root, o.dock) in owned:
            continue
        if listed:
            for n in controls_read(host, o):
                named.setdefault(n, set()).add(o.path)
        for n in mentions(host, o, root, names):
            if me is None or not (me + "/").startswith(n + "/"):
                refs[n].add(o.path)
        if me in wires:
            sources = {reading.local(root, w.owner) for c in o.inputConnectors for w in c.connections} | {reading.local(root, x) for x in reading.above(o)}
            for n in sources & wires.keys():
                wires[n].add(o.path)
    for c in root.outputConnectors:
        if c.connections and c.outOP is not None and c.outOP.name in wires:
            wires[c.outOP.name].update(w.owner.path for w in c.connections)
    return wires, refs, named


def sealed(host, o):
    """Whether the inside belongs to a file. Nobody looks there, not even for who uses what."""
    return bool((host.record(o) or {}).get("tox"))


def _code(host, o):
    return host.td.passive(o).text if o.isDAT and CODE.search(o.OPType) else ""


def controls_read(host, o):
    """Names of controls that the code of an operator reads, of whatever component. A name that a script puts together cannot be seen."""
    mode = host.modes()
    text = [p.expr if p.mode == mode.EXPRESSION else p.bindExpr for p in o.pars("*") if p.mode in (mode.EXPRESSION, mode.BIND)]
    return {n for t in [*text, _code(host, o)] for n in READS.findall(str(t or ""))}


def mentions(host, o, root, names):
    """Which of these operators the parameters and the code of `o` name."""
    base = o.parent().path if o.parent() is not None else "/"
    hits, mode = set(), host.modes()
    for p in o.pars("*"):
        if p.mode == mode.CONSTANT:
            for t in _operators_in(p):
                hits |= resolve(t, base, root, names)
            continue
        text = str((p.expr if p.mode == mode.EXPRESSION else p.bindExpr if p.mode == mode.BIND else "") or "")
        for t in QUOTED.findall(text):
            hits |= resolve(t, base, root, names)
            if "parent" in text:
                hits.update(n for n in names if posixpath.basename(n) == posixpath.basename(t))
    text = _code(host, o)
    quoted = QUOTED.findall(text)
    if root.path in text or root.name in quoted:
        return hits | set(names)
    return hits.union(*(resolve(t, base, root, names) for t in quoted))


def _operators_in(p):
    """What a constant names, if it may be operators."""
    if p.isDefault or not (p.isOP or p.isString):
        return []
    v = p.val
    named = v if isinstance(v, (list, tuple)) else [v] if hasattr(v, "path") else str(v or "").split()
    # `^name` leaves an operator out, so it is no use of it.
    return [x.path if hasattr(x, "path") else str(x) for x in named if not str(x).startswith("^")]


def resolve(text, base, root, names):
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


def referring(host, o):
    """Operator parameters anywhere in the project that name this operator, with their text."""
    found, constant = [], host.modes().CONSTANT
    for x in everywhere(host, [o.path]):
        up = x.parent().path
        for p in x.pars("*"):
            if not p.isOP or p.mode != constant or p.isDefault:
                continue
            v = p.val
            if hasattr(v, "path"):
                v = v.path
            if isinstance(v, str) and any(posixpath.normpath(posixpath.join(up, w)) == o.path for w in v.split()):
                found.append((p, v))
    return found
