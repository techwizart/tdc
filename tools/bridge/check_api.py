#!/usr/bin/env python3
"""Compares the bridge with the interface files of an installed TouchDesigner build. Parses only, imports nothing.

    python3 -I tools/bridge/check_api.py bridge BUNDLE/tdi

Checks in every file of the bridge that names used on TouchDesigner objects are declared and that calls fit the declared signatures. It cannot
show behavior: that needs a live run.

A call counts if its name is one that TouchDesigner declares. Left out are only calls of what the bridge defines itself, which is looked up there,
and the exceptions below.
"""
import ast
import collections
import pathlib
import sys

FAMILIES = {"COMP", "CHOP", "TOP", "DAT", "SOP", "MAT", "POP", "textDAT", "executeDAT"}
# Methods of plain Python values, and `log` of the runtime and the server, that share a name with a TouchDesigner method.
PLAIN = {"split", "add", "log", "close", "write"}
# Objects of the bridge by the end of the text before the dot, and the class that says which methods they have.
OBJECTS = {"host": ("introspect.py", "Host"), "journal": ("journal.py", "Journal")}
# Lists of the bridge with a call that looks like one of TouchDesigner. Each is checked: the file makes it as a list, and the call is there.
LISTS = {("execute.py", "self.results.sort"): "the results of the receipt"}


def declared(tdi):
    names, calls = set(), collections.defaultdict(list)
    for f in sorted(tdi.rglob("*.py")):
        general = f.parent.parent.name != "ops" or f.stem in FAMILIES
        for scope in ast.walk(ast.parse(f.read_text("utf-8-sig"))):
            if not isinstance(scope, (ast.ClassDef, ast.Module)):
                continue
            for n in scope.body:
                if isinstance(n, (ast.ClassDef, ast.FunctionDef)):
                    names.add(n.name)
                elif isinstance(n, ast.AnnAssign) and isinstance(n.target, ast.Name):
                    names.add(n.target.id)
                if general and isinstance(n, ast.FunctionDef):
                    a = [x.arg for x in n.args.args][isinstance(scope, ast.ClassDef) :]
                    most = 99 if n.args.vararg else len(a)
                    calls[n.name].append((len(a) - len(n.args.defaults), most, set(a + [x.arg for x in n.args.kwonlyargs])))
    return names, calls


def defined(body):
    """Functions, classes and attributes that a body defines."""
    found = {n.name for n in body if isinstance(n, (ast.FunctionDef, ast.ClassDef))}
    return found | {x.id for n in body if isinstance(n, ast.Assign) for t in n.targets for x in ast.walk(t) if isinstance(x, ast.Name)}


def outside(tree):
    """Names of modules of Python that a file imports."""
    return {a.asname or a.name for n in ast.walk(tree) if isinstance(n, ast.Import) for a in n.names} - {"td"}


def is_ours(call, name, trees):
    """Whether a call goes to something that the bridge defines, or to a module of Python."""
    before, method = ast.unparse(call.func.value), call.func.attr
    if before.split(".")[0] in outside(trees[name]):
        return True
    if before == "self":
        return any(method in defined(n.body) for n in trees[name].body if isinstance(n, ast.ClassDef))
    if before == "super()":
        return method == "__init__"
    if before.split(".")[-1] in OBJECTS:
        file, kind = OBJECTS[before.split(".")[-1]]
        return file in trees and any(method in defined(n.body) for n in trees[file].body if isinstance(n, ast.ClassDef) and n.name == kind)
    imported = {a.asname or a.name: a.name for n in ast.walk(trees[name]) if isinstance(n, ast.ImportFrom) and n.level and not n.module for a in n.names}
    module = trees.get(imported.get(before, "") + ".py")
    return module is not None and method in defined(module.body)


def bad_exceptions(trees):
    """Exceptions that nobody needs, or that are no lists."""
    out = []
    for file, call in LISTS:
        tree, target, made = trees.get(file), call.rpartition(".")[0], []
        for n in ast.walk(tree) if tree else ():
            for t in n.targets if isinstance(n, ast.Assign) else ():
                pairs = zip(t.elts, n.value.elts) if isinstance(t, ast.Tuple) and isinstance(n.value, ast.Tuple) else [(t, n.value)]
                made += [isinstance(v, (ast.List, ast.ListComp)) for x, v in pairs if ast.unparse(x) == target]
        used = tree and any(isinstance(n, ast.Call) and ast.unparse(n.func) == call for n in ast.walk(tree))
        if not used or not made or not all(made):
            out.append("%s %s is no exception: %s" % (file, call, "it is not made as a list" if used else "there is no such call"))
    return out


def check(bridge, names, calls):
    """(what is wrong in the files of the bridge, how many calls were compared)."""
    trees = {f.name: ast.parse(f.read_text("utf-8")) for f in sorted(pathlib.Path(bridge).glob("*.py"))}
    bad, checked = bad_exceptions(trees), 0
    for name, tree in trees.items():
        for n in ast.walk(tree):
            if isinstance(n, ast.Attribute) and ast.unparse(n.value) in ("td", "self.td", "host.td") and n.attr not in names:
                bad.append("%s:%d td.%s is not declared" % (name, n.lineno, n.attr))
            if not (isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute)) or n.func.attr in PLAIN or n.func.attr not in calls:
                continue
            if (name, ast.unparse(n.func)) in LISTS or is_ours(n, name, trees):
                continue
            checked += 1
            given = len(n.args)
            words = {k.arg for k in n.keywords}
            if not any(low <= given + len(words) and given <= most and words <= known for low, most, known in calls[n.func.attr]):
                bad.append("%s:%d %s does not fit the declared signature" % (name, n.lineno, ast.unparse(n)[:80]))
    return bad, checked


def main():
    bridge, tdi = map(pathlib.Path, sys.argv[1:3])
    names, calls = declared(tdi)
    if len(calls) < 100:
        sys.exit("%s does not look like the tdi directory" % tdi)
    bad, checked = check(bridge, names, calls)
    print("\n".join(bad) or "bridge calls fit the declared TouchDesigner interface (%d calls)" % checked)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
