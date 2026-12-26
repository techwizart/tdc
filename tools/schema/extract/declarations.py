"""Reads the interface files of TouchDesigner (`tdi`) as text. Never imports them. Standard library only."""
import ast, collections, json, re

# Base classes of families. They describe no operator of their own.
ABSTRACT = {"CHOP", "SOP", "TOP", "POP", "DAT", "COMP", "ObjectCOMP", "PanelCOMP", "MAT"}


def parse(path):
    return ast.parse(path.read_text(encoding="utf-8-sig"))


def fields(cls):
    return {x.target.id: {"type": ast.unparse(x.annotation), "line": x.lineno} for x in cls.body if isinstance(x, ast.AnnAssign)}


def pages(cls):
    """Page of every field, which the text behind it names."""
    out, names = {}, []
    for x in cls.body:
        if isinstance(x, ast.AnnAssign):
            names.append(x.target.id)
        elif isinstance(x, ast.Expr) and isinstance(x.value, ast.Constant) and isinstance(x.value.value, str):
            page = re.search(r"Parameter Page: ([^\n]+)", x.value.value)
            if page:
                out.update(dict.fromkeys(names, page[1].strip()))
            names = []
    return out


def collection(cls, name):
    """Fields of the nested class that the annotation of `name` points to."""
    nested = {x.name: x for x in cls.body if isinstance(x, ast.ClassDef)}
    c = nested.get(fields(cls).get(name, {}).get("type"))
    if c is None:
        return {}
    out, page = fields(c), pages(c)
    for k, x in out.items():
        if k in page:
            x["page"] = page[k]
    return out


def members(params, groups):
    """Parameters of each group. The interface declares those of one group on one line, in the order of the groups."""
    lines = collections.defaultdict(list)
    for k, x in params.items():
        lines[x["line"]].append(k)
    if len(groups) != len(lines):
        return
    for (g, x), names in zip(groups.items(), lines.values()):
        if all(g in k and params[k].get("page") == x.get("page") for k in names):
            x["members"] = names


def read(tdi):
    types = {c.name: ast.unparse(c.bases[0]) for c in parse(tdi / "parTypes.py").body if isinstance(c, ast.ClassDef)}
    ops = {}
    for file in sorted((tdi / "ops").glob("*/*.py"), key=lambda p: p.as_posix()):
        family = file.parent.name.upper()[:-1]
        for c in parse(file).body:
            if not isinstance(c, ast.ClassDef) or c.name in ABSTRACT:
                continue
            if c.name in ops:
                raise SystemExit("%s: %s is declared twice" % (file, c.name))
            params, groups = collection(c, "par"), collection(c, "parGroup")
            members(params, groups)
            for x in params.values():
                x["style"] = x["type"][3:] if x["type"] in types else None
            for x in [*params.values(), *groups.values()]:
                del x["line"]
            ops[c.name] = {"family": family, "parent": ast.unparse(c.bases[0]), "file": file.relative_to(tdi).as_posix(), "params": params, "groups": groups}
    if not ops:
        raise SystemExit("%s holds no operator declarations" % tdi)
    return ops, types


def add_help(ops, path):
    """What the parameter help says about each parameter and group: its style, label and text, and about each operator."""
    families = json.loads(path.read_text(encoding="utf-8-sig"))["help"]
    known = {k: v for f in families.values() for k, v in f.items() if k}
    told = {k: v.get("parameters", {}) for k, v in known.items()}
    for name, op in ops.items():
        op.update({at: known[name][at] for at in ("label", "summary") if known.get(name, {}).get(at)})
        for table in (op["groups"], op["params"]):
            for key, x in table.items():
                h = told.get(name, {}).get(key)
                if h:
                    x.update({to: h[at] for to, at in (("help_style", "parType"), ("label", "label"), ("help", "summary")) if h.get(at)})
    return told
