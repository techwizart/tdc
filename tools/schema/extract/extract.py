"""Reads the files of an installed TouchDesigner for `tdl schema generate`, which has these scripts inside. Starts nothing, asks no network.

Nothing is judged here: every list of menu items is written down as the page has it, and the import decides what it means.
"""
import collections, hashlib, json, re, sys

import declarations, install, pages

FORMAT = "tdl.extract/2"
FAMILIES = re.compile("_(CHOP|TOP|MAT|DAT|SOP|POP|COMP)$")
NUMBER = r"[+-]?(?:\d*\.\d+|\d+)(?:[Ee][+-]?\d+)?"
# Sentences that may name a default or a range. Only those that a person confirmed, listed in approved.json by their hash, count. `--raw` writes
# all of them, as `candidates`.
SENTENCES = {
    "default": r"\bdefault(?: value| setting)?(?: is| of| to|:| =|s to)?\s*\(?(" + NUMBER + r"|on|off|true|false)(?!\w|\.\d)",
    "range": r"(?:range(?:s| is|d)?(?: of| from| between|:)?|between|from|values? of|within|clamped to)\s*\[?\(?("
    + NUMBER + r")\s*(?:to|and|through|,|–|\.\.)\s*(" + NUMBER + r")(?!\w|\.\d)",
}  # fmt: skip


def find_pages(folder, ops):
    """The page of each operator: the one that names its Python class, or else the one with its name."""
    plain = lambda x: re.sub("[^a-z0-9]", "", x.lower())  # noqa: E731
    known, found = {plain(k): k for k in ops}, {}
    for path in sorted(folder.rglob("*.htm"), key=lambda p: p.as_posix()):
        if not FAMILIES.search(path.stem):
            continue
        named = re.search("PythonIcon.png.{0,350}?>([A-Za-z0-9_]+)_Class<", path.read_text(encoding="utf-8"))
        by_class = known.get(plain(named[1])) if named else None
        k = by_class or known.get(plain(path.stem))
        if not k or k in found and (not by_class or plain(found[k][0].stem) == plain(k)):
            continue
        found[k] = (path, "class" if by_class else "title")
    return found


def follow(path, match):
    """A page may only point to another one."""
    text = path.read_text(encoding="utf-8")
    to = re.search(r'REDIRECT <a href="\./([^"/]+\.htm)"', text)
    if to and (path.parent / to[1]).is_file():
        path, match = path.parent / to[1], "redirect"
        text = path.read_text(encoding="utf-8")
    return path, match, pages.parse(text)


def described(page):
    """What a page says about the operator itself and its connectors."""
    told = pages.inputs(page)
    out = {"input_indices": [i for i, _ in told], "inputs": {str(i): t for i, t in told if t}, "summary": pages.summary(page)}
    m = re.search(r"(?i)up to (three|\d+) (?:possible |multi-channel )?input(?:s| CHOPs)\b", pages.squeeze(page.text()))
    if m:
        out["max_inputs_hint"] = 3 if m[1].lower() == "three" else int(m[1])
    return out


def scan(found, op, name, text, source):
    """Notes the sentences about a number or a switch."""
    if op["params"].get(name, {}).get("type") not in ("ParFloat", "ParInt", "ParToggle"):
        return
    text = " ".join(text.replace("'", "").split())
    for what, pattern in SENTENCES.items():
        for m in re.finditer(pattern, text, re.I):
            found[(what, name, m.groups(), text[max(0, m.start() - 55) : m.end() + 55])].append(source)


def approve(ops, found, approved):
    for (what, name, values, text), sources in found.items():
        digest = hashlib.sha256(text.encode()).hexdigest()
        for k, source in sources:
            if digest not in approved.get("%s.%s" % (k, name), {}).get(what, []):
                continue
            p = ops[k]["params"][name]
            one = {"ParToggle": lambda z: z.lower() in ("true", "on"), "ParFloat": float, "ParInt": int}[p["type"]]
            value = one(values[0]) if what == "default" else [one(z) for z in values]
            hint = p.setdefault(what + "_hint", {"value": value, "sources": []})
            if hint["value"] != value:
                raise SystemExit("%s.%s: two confirmed sentences disagree about the %s" % (k, name, what))
            hint["sources"].append(source)


def read(tdi, parameter_help, folder, approved):
    ops, types = declarations.read(tdi)
    told = declarations.add_help(ops, parameter_help)
    where, found = find_pages(folder, ops), collections.defaultdict(list)
    for k, op in ops.items():
        for name, h in told.get(k, {}).items():
            scan(found, op, name, h.get("summary") or "", (k, "json"))
        if k not in where:
            continue
        path, match, page = follow(*where[k])
        op["docs"] = {"title": path.name, "match": match, **described(page)}
        for name, text, rows in pages.entries(page):
            scan(found, op, name, text, (k, "html"))
            x = op["params"].get(name) or op["groups"].get(name)
            if x is None:
                continue
            if rows:
                x.setdefault("lists", []).append(rows)
            if not x.get("help"):
                x["text"] = pages.about(text)
    approve(ops, found, approved)
    return {"operators": ops, "types": types, "candidates": [[*k, sorted(v)] for k, v in sorted(found.items())]}


def main(asked):
    """`asked` holds the folder, the options and the confirmed sentences. The answer goes to standard output as one JSON object."""
    sources, builds, platforms = install.locate(asked["install"])
    build, notes, others = install.settle("build", "--build", asked["build"], builds, "2025.33550")
    platform, more, other = install.settle("platform", "--platform", asked["platform"], platforms, "Windows or 'macOS arm64'")
    out = {"format": FORMAT, "build": "%s %s" % (build, platform), "notes": notes + more, "files_of": others + other}
    out.update(read(*sources, asked["approved"]))
    sys.stdout.buffer.write(json.dumps(out, ensure_ascii=False).encode("utf-8", "replace"))
