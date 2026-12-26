"""Who uses an operator or a control: wires, operator parameters, and names in expressions and code."""
import fnmatch
import posixpath
import re

from . import reading
from .rules import SYSTEM, place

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


def consumers(host, scope, kids, owned, limit):
    """Static uses of each operator in `kids` from outside the managed set: (wires, references, controls by parameter name), or None when unknown.

    Follows wires, operator parameters, quoted paths in expressions and paths in code DATs. A path that a
    script assembles at run time cannot be seen.
    """
    root = host.root(scope)
    names = list(kids)
    wires, refs, named = {n: set() for n in names}, {n: set() for n in names}, {}
    listed = any((host.record(x) or {}).keys() & {"controls", "tox"} for x in [root, *kids.values()] if x.isCOMP)
    # The names by their last part, for code that finds an operator from another place.
    last = {}
    for n in names:
        last.setdefault(posixpath.basename(n), set()).add(n)
    mine = [host.bridge.path] if host.bridge is not None and host.bridge.valid else []
    base = root.path + "/"
    for seen, o in enumerate(everywhere(host, mine), 1):
        if seen > limit:
            return None
        me = o.path[len(base):] if o.path.startswith(base) else None
        # What TouchDesigner docks at an operator of the program comes and goes with it.
        if me in owned or o.dock is not None and reading.local(root, o.dock) in owned:
            continue
        constants, texts = said(host, o)
        code = _code(host, o)
        if listed:
            for n in controls_read(texts, code):
                named.setdefault(n, set()).add(o.path)
        for n in mentions(o, root, wires, last, constants, texts, code):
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


def said(host, o):
    """What the parameters of an operator say: constants that may name operators, and the texts of expressions and binds."""
    mode, constants, texts = host.modes(), [], []
    for p in o.pars("*"):
        how = p.mode
        if how == mode.CONSTANT:
            constants.extend(_operators_in(p))
        elif how == mode.EXPRESSION or how == mode.BIND:
            texts.append(str((p.expr if how == mode.EXPRESSION else p.bindExpr) or ""))
    return constants, texts


def controls_read(texts, code):
    """Names of controls that the code of an operator reads, of whatever component. A name that a script puts together cannot be seen."""
    return {n for t in [*texts, code] for n in READS.findall(str(t or ""))}


def mentions(o, root, names, last, constants, texts, code):
    """Which of these operators the parameters and the code of `o` name. `last` are the names by their last part."""
    hits = set()
    for t in constants:
        hits |= _named(t, o.path, root, names)
    for text in texts:
        for t in QUOTED.findall(text):
            hits |= _named(t, o.path, root, names)
            if "parent" in text:
                hits |= last.get(posixpath.basename(t), set())
    quoted = QUOTED.findall(code)
    if root.path in code or root.name in quoted:
        return hits | set(names)
    return hits.union(*(_named(t, o.path, root, names) for t in quoted))


def _operators_in(p):
    """What a constant names, if it may be operators."""
    if p.isDefault or not (p.isOP or p.isString):
        return []
    v = p.val
    named = v if isinstance(v, (list, tuple)) else [v] if hasattr(v, "path") else str(v or "").split()
    # `^name` leaves an operator out, so it is no use of it.
    return [x.path if hasattr(x, "path") else str(x) for x in named if not str(x).startswith("^")]


def _named(text, at, root, names):
    """The operators of `names` that a word in the operator with the path `at` means, or may mean if it is a pattern."""
    path = posixpath.normpath(text) if text.startswith("/") else place(at, text)
    if path is None or not path.startswith(root.path + "/"):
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
        for p in x.pars("*"):
            if not p.isOP or p.mode != constant or p.isDefault:
                continue
            v = p.val
            if hasattr(v, "path"):
                v = v.path
            if isinstance(v, str) and any(place(x.path, w) == o.path for w in v.split()):
                found.append((p, v))
    return found
