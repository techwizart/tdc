"""Independent TDXN checker. Shares no code with the compiler and never contacts a host.

usage: check_tdxn.py [--catalog CATALOG.json] SCHEMA.yaml DOCUMENT...
       check_tdxn.py [--catalog CATALOG.json] --self-test SCHEMA.yaml

A document passes when it satisfies the published schema and when its names are unique, its classes
and parameters exist in the catalog, and its wires lead to operators. Exit status: 0 when every
document passes, 1 when one fails, 2 when the checker itself cannot run.
"""
import argparse
import copy
import json
import math
import re
import sys
from pathlib import Path

import yaml
from jsonschema import Draft202012Validator

SCHEMAS = Path(__file__).resolve().parent.parent / "schemas"
CATALOG = SCHEMAS / f"td-{json.loads((SCHEMAS / 'default.json').read_text())['catalog']}.json"
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")


class Loader(yaml.SafeLoader):
    """Safe YAML that refuses repeated keys, which PyYAML would silently merge."""

    def construct_mapping(self, node, deep=False):
        seen = set()
        for key, _ in node.value:
            k = self.construct_object(key, deep=True)
            if not isinstance(k, str):
                raise yaml.constructor.ConstructorError(None, None, f"key {k!r} is not a string", key.start_mark)
            if k in seen:
                raise yaml.constructor.ConstructorError(None, None, f"key {k!r} is repeated", key.start_mark)
            seen.add(k)
        return super().construct_mapping(node, deep)


def network(ops, defaults, path, classes, errors):
    names = [op["name"] for op in ops]
    for name in sorted({n for n in names if names.count(n) > 1}):
        errors.append(f"{path}/{name}: name is used {names.count(name)} times")
    for op in ops:
        at = f"{path.rstrip('/')}/{op['name']}"
        if not NAME.match(op["name"]):
            errors.append(f"{at}: invalid operator name")
        known = classes.get(op["type"])
        if known is None:
            errors.append(f"{at}: class {op['type']} is not in the catalog")
        else:
            params = {**defaults.get(op["type"], {}).get("parameters", {}), **op.get("parameters", {})}
            for key, value in params.items():
                if key not in known["params"]:
                    errors.append(f"{at}: {op['type']} has no parameter {key!r}")
                if isinstance(value, float) and not math.isfinite(value):
                    errors.append(f"{at}: parameter {key!r} is not finite")
        for field in ("inputs", "comp_inputs"):
            slots = set()
            for i, wire in enumerate(op.get(field, [])):
                if wire is None:
                    continue
                source = wire if isinstance(wire, str) else wire["source"]
                slot = i if isinstance(wire, str) else wire.get("index", i)
                if slot in slots:
                    errors.append(f"{at}: {field} fills slot {slot} twice")
                slots.add(slot)
                near = source.removeprefix(path.rstrip("/") + "/")
                if "/" not in near and near not in names:
                    errors.append(f"{at}: {field}[{slot}] comes from missing operator {source!r}")
        network(op.get("children", []), defaults, at, classes, errors)


def check(doc, validator, catalog):
    """Every problem of one parsed document."""
    errors = [f"schema: /{'/'.join(map(str, e.absolute_path))}: {e.message[:300]}" for e in validator.iter_errors(doc)]
    if errors:
        return errors
    if doc["td_build"] != catalog["build"]:
        errors.append(f"document is for build {doc['td_build']}, the catalog describes {catalog['build']}")
    defaults = doc.get("type_defaults", {})
    errors += [f"type_defaults: class {c} is not in the catalog" for c in defaults if c not in catalog["classes"]]
    network(doc["operators"], defaults, doc["network_path"], catalog["classes"], errors)
    return errors


def self_test(validator, catalog):
    """The checker must accept one good document and reject each broken variant for its own reason."""
    good = {
        "format": "tdxn", "version": "2.2", "generator": "self-test", "td_build": catalog["build"], "network_path": "/project1/x",
        "options": {"include_dat_content": False},
        "operators": [
            {"name": "a", "type": "constantCHOP", "parameters": {"const0value": 0.25}},
            {"name": "b", "type": "mathCHOP", "inputs": [None, "a", {"source": "a", "out": 1}], "parameters": {"gain": "=me.digits"}},
            {"name": "c", "type": "baseCOMP", "children": [{"name": "a", "type": "nullTOP"}]},
        ],
    }
    ops = lambda d: d["operators"]
    broken = [
        ("schema:", lambda d: d.pop("options")),
        ("schema:", lambda d: ops(d)[0].update(surprise=1)),
        ("schema:", lambda d: ops(d)[2]["children"][0].pop("type")),
        ("not in the catalog", lambda d: ops(d)[0].update(type="imaginaryCHOP")),
        ("not in the catalog", lambda d: ops(d)[2]["children"][0].update(type="imaginaryTOP")),
        ("has no parameter", lambda d: ops(d)[1].update(parameters={"gian": 2.0})),
        ("has no parameter", lambda d: d.update(type_defaults={"mathCHOP": {"parameters": {"gian": 2.0}}})),
        ("missing operator", lambda d: ops(d)[1].update(inputs=["ghost"])),
        ("missing operator", lambda d: ops(d)[1].update(inputs=["/project1/x/ghost"])),
        ("missing operator", lambda d: ops(d)[2]["children"][0].update(inputs=["b"])),
        ("name is used 2 times", lambda d: ops(d)[1].update(name="a")),
        ("fills slot 1 twice", lambda d: ops(d)[1].update(inputs=[{"source": "a", "index": 1}, "a"])),
        ("invalid operator name", lambda d: ops(d)[2].update(name="1 c")),
        ("not finite", lambda d: ops(d)[0].update(parameters={"const0value": math.inf})),
        ("document is for build", lambda d: d.update(td_build="1")),
    ]
    failures = [f"good document rejected: {e}" for e in check(good, validator, catalog)]
    for i, (want, damage) in enumerate(broken):
        doc = copy.deepcopy(good)
        damage(doc)
        found = check(doc, validator, catalog)
        if not any(want in e for e in found):
            failures.append(f"broken document {i} was not rejected with {want!r}: {found}")
    for text in ("a: 1\na: 2", "1: 2", "a: [", "!!python/object/apply:os.getcwd []"):
        try:
            yaml.load(text, Loader)
            failures.append(f"malformed text was accepted: {text!r}")
        except yaml.YAMLError:
            pass
    return failures, len(broken) + 4


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--catalog", type=Path, default=CATALOG)
    args.add_argument("--self-test", action="store_true")
    args.add_argument("schema", type=Path)
    args.add_argument("documents", type=Path, nargs="*")
    a = args.parse_args()
    if a.self_test == bool(a.documents):
        args.error("give documents or --self-test")
    schema = yaml.safe_load(a.schema.read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    validator = Draft202012Validator(schema)
    catalog = json.loads(a.catalog.read_text(encoding="utf-8"))
    if a.self_test:
        failures, count = self_test(validator, catalog)
        print("\n".join(failures) if failures else f"self-test: {count} broken inputs rejected")
        return bool(failures)
    failed = False
    for path in a.documents:
        try:
            errors = check(yaml.load(path.read_text(encoding="utf-8"), Loader), validator, catalog)
        except (OSError, UnicodeDecodeError, yaml.YAMLError, RecursionError) as e:
            errors = [f"cannot be read: {e}"]
        for e in errors:
            print(f"{path}: {e}", file=sys.stderr)
        print(f"{path}: {'FAILED' if errors else 'ok'}")
        failed |= bool(errors)
    return failed


if __name__ == "__main__":
    try:
        sys.exit(int(main()))
    except Exception as e:  # An internal failure must never look like a verdict on a document.
        print(f"check_tdxn: {type(e).__name__}: {e}", file=sys.stderr)
        sys.exit(2)
