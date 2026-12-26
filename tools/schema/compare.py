#!/usr/bin/env python3
"""Checks that a catalog lost nothing that an earlier extraction of the same files had.

usage: compare.py REFERENCE_SCHEMA CATALOG

New facts are welcome. A menu of the reference has to come back with the same items in the same order.
"""
import json, sys


def lost(old, new):
    for n, op in old.items():
        k = new.get(n)
        if k is None or [k[f] for f in ("family", "parent", "file")] != [op[f] for f in ("family", "parent", "file")]:
            yield n
            continue
        if {g: x["members"] for g, x in op["groups"].items() if len(x.get("members", [])) > 1} != k.get("groups", {}):
            yield n + ": groups"
        for p, x in op["params"].items():
            q = k["params"].get(p, {})
            same = [x["type"], x.get("page", ""), x.get("style")] == [q.get("type"), q.get("page"), q.get("style")]
            same &= x.get("help_style") in (None, q.get("help_style"))
            for a, b in (("default_hint", "default"), ("range_hint", "range")):
                same &= a not in x or x[a]["value"] == q.get(b, {}).get("value")
            same &= "menu_hint" not in x or x["menu_hint"]["values"] == q.get("menu", {}).get("values")
            if not same:
                yield "%s.%s" % (n, p)


def main(reference, catalog):
    old, new = (json.load(open(f, encoding="utf-8")) for f in (reference, catalog))
    if old["build"] != "%s %s" % (new["build"], new["platform"]):
        sys.exit("%s describes another build" % reference)
    bad = list(lost(old["operators"], new["classes"]))
    if bad:
        sys.exit("lost or changed: %s" % ", ".join(bad[:20]))
    print("nothing of the reference is lost: %d classes" % len(old["operators"]))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
