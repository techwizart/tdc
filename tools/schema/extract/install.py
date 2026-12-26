"""Finds the declarations in the folder of an installation, or in a copy of a part of it. Reads files, runs none of them."""
import os, pathlib, re

BUILD = re.compile(r"(?<!\d)(20\d\d\.\d{4,6})(?!\d)")
# What a copy has to hold: how it is recognized, and where an installation usually has it.
PARTS = (
    ("the interface files", "bin/lib/tdi", lambda p: p.name.lower() == "tdi" and (p / "parTypes.py").is_file()),
    ("the parameter help", "Config/TDParameterHelp.json", lambda p: p.name.lower() == "tdparameterhelp.json" and p.is_file()),
    ("the offline help", "https.docs.derivative.ca", lambda p: p.name.lower().endswith("docs.derivative.ca") and p.is_dir()),
)
# First bytes of a program for macOS, by processor.
MACHINES = {b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01": "macOS arm64", b"\xcf\xfa\xed\xfe\x07\x00\x00\x01": "macOS x86_64"}


def names(root):
    """Every file and folder below root, in an order that does not depend on the computer."""
    for at, dirs, files in os.walk(root):
        dirs.sort()
        for n in sorted(dirs + files):
            yield pathlib.Path(at, n)


def version(program):
    """The version that a program for Windows states about itself."""
    data = program.read_bytes()
    for word in ("ProductVersion", "FileVersion"):
        at = data.find(word.encode("utf-16-le"))
        m = BUILD.search(data[at : at + 120].decode("utf-16-le", "ignore")) if at >= 0 else None
        if m:
            return m[1]


def locate(root):
    """The three sources, and what the folder says about its build and platform."""
    root = pathlib.Path(root)
    if not root.is_dir():
        raise SystemExit("%s is not a folder" % root)
    found, builds, platforms = {}, {}, {}
    named = BUILD.search(root.resolve().name)
    if named:
        builds[named[1]] = "the name of the folder"
    for p in names(root):
        for what, _, good in PARTS:
            if what not in found and good(p):
                found[what] = p
        if p.name == "TouchDesigner.exe" and p.is_file():
            platforms.setdefault("Windows", p.name)
            builds.setdefault(version(p), p.name)
        elif p.name == "TouchDesigner" and p.parent.name == "MacOS" and p.is_file():
            with p.open("rb") as f:
                platforms.setdefault(MACHINES.get(f.read(8)), "MacOS/" + p.name)
        elif p.name == "Info.plist" and p.parent.name == "Contents" and p.parent.parent == root:
            m = re.search(rb"<key>CFBundle(?:Short)?Version\w*</key>\s*<string>([^<]*)", p.read_bytes())
            m = m and BUILD.search(m[1].decode("utf-8", "replace"))
            builds.setdefault(m and m[1], p.name)
    missing = ["%s (%s)" % (what, usual) for what, usual, _ in PARTS if what not in found]
    if missing:
        raise SystemExit("%s lacks %s; a copy of an installation needs these three" % (root, ", ".join(missing)))
    builds.pop(None, None)
    platforms.pop(None, None)
    return [found[what] for what, _, _ in PARTS], builds, platforms


def settle(what, option, given, told, example):
    """The value of an option, or else what the folder says; a note about that; and what the files say instead, if they contradict the option.
    Two answers are none."""
    listed = ", ".join("%s (%s)" % x for x in sorted(told.items()))
    if given:
        if not told or given in told:
            return given, [], []
        return given, ["you gave the %s %s, but the folder says %s" % (what, given, listed)], ["%s %s" % (what, listed)]
    if len(told) == 1:
        return next(iter(told)), ["%s: %s" % (what, listed)], []
    why = "says different things about its %s: %s" % (what, listed) if told else "does not say its %s" % what
    raise SystemExit("the folder %s; add %s, such as %s" % (why, option, example))
