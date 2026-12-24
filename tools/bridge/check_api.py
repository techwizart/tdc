#!/usr/bin/env python3
"""Compares the bridge with the interface files of an installed TouchDesigner build. Parses only, imports nothing.

    python3 -I tools/bridge/check_api.py bridge BUNDLE/tdi

Checks that names used on TouchDesigner objects are declared and that calls fit the declared signatures. It cannot
show behavior: that needs a live run.
"""
import ast
import collections
import pathlib
import sys

FILES = ("introspect.py", "manage.py", "install.py", "runtime.py")
FAMILIES = {"COMP", "CHOP", "TOP", "DAT", "SOP", "MAT", "POP", "textDAT", "executeDAT"}
# Methods of plain Python values and of the bridge itself that share a name with a TouchDesigner method.
PLAIN = {"split", "add", "log", "look", "load", "close", "write", "run_plan"}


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


def main():
    bridge, tdi = map(pathlib.Path, sys.argv[1:3])
    names, calls = declared(tdi)
    if len(calls) < 100:
        sys.exit("%s does not look like the tdi directory" % tdi)
    bad, checked = [], 0
    for name in FILES:
        for n in ast.walk(ast.parse((bridge / name).read_text("utf-8"))):
            if isinstance(n, ast.Attribute) and isinstance(n.value, ast.Name) and n.value.id == "td" and n.attr not in names:
                bad.append("%s:%d td.%s is not declared" % (name, n.lineno, n.attr))
            if isinstance(n, ast.Attribute) and ast.unparse(n.value) == "self.td" and n.attr not in names:
                bad.append("%s:%d td.%s is not declared" % (name, n.lineno, n.attr))
            if not (isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute)) or n.func.attr in PLAIN or n.func.attr not in calls:
                continue
            if isinstance(n.func.value, ast.Name) and n.func.value.id in ("self", "config", "r"):
                continue
            checked += 1
            given = len(n.args)
            words = {k.arg for k in n.keywords}
            if not any(low <= given + len(words) and given <= most and words <= known for low, most, known in calls[n.func.attr]):
                bad.append("%s:%d %s does not fit the declared signature" % (name, n.lineno, ast.unparse(n)[:80]))
    print("\n".join(bad) or "bridge calls fit the declared TouchDesigner interface (%d calls)" % checked)
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
