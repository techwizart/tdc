#!/usr/bin/env python3
"""Holds the bridge and its tests together. Needs no TouchDesigner. Parses only, imports nothing.

    python3 -I tools/bridge/check_package.py modules bridge
    python3 -I tools/bridge/check_package.py tests tests/bridge [both]

`modules` checks that `MODULES` in install.py names every module once, after those that it imports. `tests` prints the names of all test modules, with
`both` only those that also run on the private address.
"""
import ast
import pathlib
import sys

# Not loaded from a DAT of its own: the package itself has another name there, and the installer stays outside.
APART = ("__init__", "install")
# Test modules that run on loopback only, and why. Every other one runs on the private address as well.
LOOPBACK = {
    "test_conformance": "drives whole sessions of a person; the way over HTTP is that of the others",
    "test_package": "asks about files and texts",
    "test_panel": "asks about controls; the way over HTTP is that of the others",
    "test_prepared": "calls the parts behind HTTP itself",
    "test_round": "asks about programs; the way over HTTP is that of the others",
    "test_tox": "asks about files; the way over HTTP is that of the others",
}


def listed(install):
    """`MODULES` as the text of install.py has it."""
    for n in install.body:
        if isinstance(n, ast.Assign) and [ast.unparse(t) for t in n.targets] == ["MODULES"]:
            return ast.literal_eval(n.value)
    raise ValueError("install.py has no MODULES")


def names(body):
    """What the body of a module defines or imports."""
    out = set()
    for n in body:
        if isinstance(n, (ast.FunctionDef, ast.ClassDef)):
            out.add(n.name)
        elif isinstance(n, (ast.Import, ast.ImportFrom)):
            out.update((a.asname or a.name).split(".")[0] for a in n.names)
        elif isinstance(n, (ast.Assign, ast.AnnAssign)):
            out.update(x.id for x in ast.walk(n) if isinstance(x, ast.Name) and isinstance(x.ctx, ast.Store))
        else:
            out.update(x for part in ("body", "handlers", "orelse", "finalbody") for x in names(getattr(n, part, ())))
    return out


def module_problems(bridge):
    """What is wrong with `MODULES` and with the imports inside the package, wherever in a file they stand."""
    trees = {f.stem: ast.parse(f.read_text("utf-8")) for f in sorted(pathlib.Path(bridge).glob("*.py"))}
    modules = listed(trees["install"])
    out = ["MODULES names %s, and there is no such file" % m for m in modules if m not in trees]
    out += ["MODULES names %s more than once" % m for m in sorted({m for m in modules if modules.count(m) > 1})]
    out += ["MODULES names %s, which is never loaded from a DAT" % m for m in APART if m in modules]
    out += ["%s.py is missing in MODULES of install.py" % m for m in trees if m not in modules and m not in APART]
    # The installer comes last: TouchDesigner imports it from the directory, with everything else there.
    order = ["__init__", *(m for m in modules if m in trees and m not in APART), "install"]
    for at, m in enumerate(order):
        for n in ast.walk(trees[m]):
            out += ["%s.py:%d %s" % (m, n.lineno, why) for why in _import_problems(n, trees, set(order[:at]))]
    return out


def _import_problems(n, trees, loaded):
    if isinstance(n, ast.Import) or isinstance(n, ast.ImportFrom) and not n.level:
        found = [a.name for a in n.names] if isinstance(n, ast.Import) else [n.module]
        return ["%s: inside TouchDesigner the package has another name; use a relative import" % x for x in found if x.split(".")[0] == "bridge"]
    if not isinstance(n, ast.ImportFrom):
        return []
    if n.level > 1:
        return ["the import leaves the package"]
    if n.module is None:
        wanted = [a.name for a in n.names if a.name not in names(trees["__init__"].body)]
    else:
        wanted = [n.module]
    out = ["there is no module %s" % m if m not in trees else "%s is loaded later" % m for m in wanted if m not in loaded]
    if n.module in trees:
        out += ["%s has no %s" % (n.module, a.name) for a in n.names if a.name not in names(trees[n.module].body)]
    return out


def test_modules(tests, both=False):
    """The names of all test modules in a directory, or of those that run on both addresses."""
    found = sorted(f.stem for f in pathlib.Path(tests).glob("test_*.py"))
    gone = sorted(set(LOOPBACK) - set(found))
    if gone:
        raise ValueError("LOOPBACK names %s, and there is no such file" % ", ".join(gone))
    return [t for t in found if not both or t not in LOOPBACK]


def main():
    what, where = sys.argv[1:3]
    if what == "tests":
        print(" ".join(test_modules(where, sys.argv[3:] == ["both"])))
        return
    bad = module_problems(where)
    print("\n".join(bad) or "every module of the bridge is in MODULES, after those that it imports")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
