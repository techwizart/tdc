"""Decisions that need no TouchDesigner: names of fields, the list of controls, what may happen to a parameter, an operator or a file, and
which approval that needs. Some tables exist in Rust as well; fixtures in `tests/fixtures/bridge` keep both equal."""
import json
import math
import posixpath
import re
import struct

KEY = "tdl_bridge"
SYSTEM = ("/sys", "/ui", "/local", "/perform")
# End of the logical id of a component whose contents belong to the program.
INSIDE = "/@"
# Field of a component that lists its controls as JSON text. Their positions belong to the person who moves them.
CONTROLS = "@controls"
# Beginning of the field for a switch of an operator, such as `@flag.render`, and the switches that a plan may move.
FLAG = "@flag."
SWITCHES = ("render", "display", "viewer", "bypass", "lock", "allowCooking", "activeViewer", "export")
# Texts beside the switches, with the same kind of field.
LOOKS = ("comment", "color")
# Switches that people move while they work. A plan sets them on new operators only, and nothing remembers them.
PERSONAL = ("activeViewer",)
# Field of a component that holds nothing of what TouchDesigner puts into a new one, and its only value.
INITIAL, EMPTY = "@initial", "empty"
# Field of a component from a file: which file, as JSON text. Its parameters and wires belong to the program, its inside to nobody here.
TOX = "@tox"
# Field of a component under another one: a wire from the bottom of that one to its top. Its value is the name of the one above.
UNDER = "@under"
# Operators whose wires bring what the other one had one frame before, so a loop through them is no circle. The same as `delays` in
# `schemas/contracts.json`.
DELAYS = ("feedbackCHOP",)
# Most inputs, outputs and operators in one parameter that a plan may name. Most letters of a text and of a parameter name of a control, most controls of
# a component and of a block. The compiler refuses more with the same numbers.
MOST, TEXT, NAME, LIST, ROWS = 1000, 999, 81, 500, 100
# Name of the managed root itself. It is listed only when it has controls.
ROOT = "."
# Kind in the list, style in TouchDesigner, last letters of the parameters. A `pick` has the style that it names itself.
KINDS = {
    "float": ("Float", ""), "int": ("Int", ""), "toggle": ("Toggle", ""), "pulse": ("Pulse", ""), "momentary": ("Momentary", ""), "choice": ("Menu", ""),
    "combo": ("StrMenu", ""), "text": ("Str", ""), "file": ("File", ""), "savefile": ("FileSave", ""), "folder": ("Folder", ""), "header": ("Header", ""),
    "color": ("RGB", "rgb"), "rgba": ("RGBA", "rgba"), "xy": ("XY", "xy"), "xyz": ("XYZ", "xyz"), "xyzw": ("XYZW", "xyzw"), "uv": ("UV", "uv"),
    "uvw": ("UVW", "uvw"), "wh": ("WH", "wh"), "python": ("Python", ""), "sequence": ("Sequence", ""),
}  # fmt: skip
PICKS = ("OP", "CHOP", "TOP", "SOP", "POP", "DAT", "COMP", "MAT", "Object", "PanelCOMP", "TOPMulti")


# A word that TouchDesigner reads as one operator: `clock`, `../clock`, `../leg/knee`, or dots alone. Patterns are none.
WAY = re.compile(r"(?:[A-Za-z_][A-Za-z0-9_]*|\.\.?)(?:/(?:[A-Za-z_][A-Za-z0-9_]*|\.\.?)?)*", re.ASCII)


class HostError(RuntimeError):
    """TouchDesigner did not do what was asked."""


def _number(x):
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _word(x):
    return isinstance(x, str) and len(x) <= TEXT


def _switch(x):
    return isinstance(x, bool)


# Fields of a control, and what each may hold.
FIELDS = {
    "label": _word, "page": _word, "help": _word, "enable": _word, "line": _switch, "locked": _switch, "clamp": _switch, "min": _number, "max": _number,
    "of": PICKS.__contains__, "choices": lambda x: isinstance(x, list) and all(map(_word, x)), "labels": lambda x: isinstance(x, list) and all(map(_word, x)),
    "rows": lambda x: isinstance(x, list) and 0 < len(x) <= ROWS and all(_known(r, r"[a-z][a-z0-9]*") and r["kind"] not in ("header", "sequence") for r in x), "default": lambda x: True, "kind": _word, "name": _word,
}  # fmt: skip


def _known(r, name=r"[A-Z][a-z0-9]*"):
    """Whether one row is a control that this bridge knows. A row without a field that it needs raises KeyError."""
    kind, d = r["kind"], r.get("default")
    letters = "" if kind == "pick" else KINDS[kind][1]
    if not all(k in FIELDS and FIELDS[k](v) for k, v in r.items()) or not re.fullmatch(name, r["name"]) or len(r["name"]) > NAME or "label" not in r:
        return False
    if kind in ("header", "pulse", "momentary"):
        return "default" not in r
    if kind == "sequence":
        fields = [n for x in r["rows"] for n in parts(x)]
        return type(d) is int and 1 <= d <= 100 and len(set(fields)) == len(fields) and all(x.get("enable", fields[0]) in fields for x in r["rows"])
    if letters:
        return isinstance(d, list) and len(d) == len(letters) and all(map(_number, d))
    if kind in ("float", "int"):
        inside = r["min"] <= d <= r["max"] or r.get("clamp") is False
        return _number(d) and r["min"] < r["max"] and inside and (kind == "float" or all(type(x) is int for x in (d, r["min"], r["max"])))
    if kind == "toggle":
        return _switch(d)
    if kind in ("choice", "combo") and (not r["choices"] or len(r.get("labels", r["choices"])) != len(r["choices"])):
        return False
    return _word(d) and (kind != "pick" or "of" in r) and (kind != "choice" or d in r["choices"])


def controls(text):
    """The checked list of controls in a field, or ValueError."""
    try:
        rows = json.loads(text)
        fine = isinstance(rows, list) and 0 < len(rows) <= LIST and all(_known(r) for r in rows)
        names = [n for r in rows for n in parts(r)] if fine else []
        numbered = [r["name"] for r in rows if r["kind"] == "sequence"] if fine else []
        fine = fine and len(set(names)) == len(names) and not any(within(numbered, n) for n in names) and all(r.get("enable", names[0]) in names for r in rows)
    except (KeyError, TypeError, ValueError, AttributeError, IndexError):
        fine = False
    if not fine:
        raise ValueError("not a list of controls that this bridge knows")
    return rows


def in_block(r, i):
    """The controls of block `i` of a sequence, with the names that TouchDesigner gives them there."""
    name = lambda n: "%s%d%s" % (r["name"], i, n)  # noqa: E731
    return [dict(x, name=name(x["name"]), **({"enable": name(x["enable"])} if "enable" in x else {})) for x in r["rows"]]


def within(sequences, name):
    """The one of these sequences in whose blocks a parameter stands, or None."""
    return next((s for s in sequences if re.match(re.escape(s) + "[0-9]+[a-z]", name)), None)


def described(rows, name):
    """The control to which a parameter belongs, in whatever block, or None."""
    for r in rows:
        if name in parts(r):
            return r
        m = re.match(re.escape(r["name"]) + "([0-9]{1,3})[a-z]", name) if r["kind"] == "sequence" else None
        if m:
            return described(in_block(r, int(m[1])), name)
    return None


def parts(r):
    """Names of the parameters of one control. A sequence counts as the one that adds and removes its blocks."""
    return [r["name"] + c for c in ("" if r["kind"] == "pick" else KINDS[r["kind"]][1])] or [r["name"]]


def style(r):
    return r["of"] if r["kind"] == "pick" else KINDS[r["kind"]][0]


def reads(name):
    """What `Par.style` says. Observed in build 2025.33230: two or three numbers have the style of four."""
    return {"XY": "XYZW", "XYZ": "XYZW", "UV": "UVW", "RGB": "RGBA"}.get(name, name)


def block(sequences, name):
    """A parameter of a later block of a numbered sequence: (sequence, index, the same parameter in the first block), or None."""
    for s in sequences:
        m = re.fullmatch(r"([1-9][0-9]{0,2})(\D\w*)?", name[len(s):]) if name.startswith(s) else None
        if m:
            return s, int(m[1]), "%s0%s" % (s, m[2] or "")
    return None



def _follow(parts, word):
    """The names from the root after a walk from there. Empty ones and `.` lead nowhere. None above the root."""
    for p in word.split("/"):
        if p == "..":
            if not parts:
                return None
            parts.pop()
        elif p not in ("", "."):
            parts.append(p)
    return "/".join(parts)


def _walk(at, word):
    """Where a word leads from the operator named `at`: empty for the root, None if it leaves it or is a full path. `.` in front starts at the
    operator itself, and so do dots alone that end with `..`; everything else starts in the network around it. Observed in build 2025.33230, in
    parameters and in `op('...')`. The same as `walk` in `graph/names.rs`; tests/fixtures/bridge/paths.json holds cases for both."""
    if not word or word.startswith("/"):
        return None
    parts = word.split("/")
    own = parts[0] == "." or parts[-1] == ".." and set(parts) <= {".", ".."}
    start = at if own and at != ROOT else at.rpartition("/")[0]
    return _follow([p for p in start.split("/") if p], word)


def place(at, word):
    """The path to which a word leads from the operator with the path `at`, or None if it leads out of the project."""
    path = _follow([], word) if word.startswith("/") else _walk(at.strip("/"), word)
    return None if path is None else "/" + path


def resolve(at, text):
    """The operator that `op('text')` in the operator named `at` means, as a name from the root. Inverse of `relative`. Unlike a parameter,
    `op` finds nothing by a name with a slash behind it."""
    if text.endswith("/") and text != "/" and not text.endswith("../"):
        return text
    name = place(at, text) if text.startswith("/") else _walk(at, text)
    return text if name is None else name or ROOT


def relative(at, name):
    """How the operator named `at` calls another one, both named from the root. A component around it is called by its name, too."""
    if name.startswith("/"):
        return name
    up, down = [p for p in at.split("/")[:-1] if p], name.split("/")
    same = len(posixpath.commonprefix([up, down[:-1]]))
    return "../" * (len(up) - same) + "/".join(down[same:])


def _ways(text):
    words = text.split()
    return words if words and all(w.startswith("/") or WAY.fullmatch(w) for w in words) else None


def inward(root, at, text):
    """Names from the root for what an operator parameter of the operator with the path `at` holds. Text in the root is such a name already."""
    words, near = _ways(text), at.rpartition("/")[0] == root
    if words is not None and len(words) == 1 and text.startswith("/"):
        return place(at, words[0]) or text
    if words is None or near and all(w.startswith("/") or place(at, w) == root + "/" + w for w in words):
        return text
    out = []
    for w in words:
        path = place(at, w)
        out.append(path[len(root) + 1:] if path is not None and path.startswith(root + "/") else w)
    return " ".join(out)


def outward(root, at, text):
    """Inverse of `inward`."""
    words = _ways(text)
    if words is None or at.rpartition("/")[0] == root or words[0].startswith("."):
        return text
    return " ".join(w if w.startswith(("/", ".")) else relative(at.strip("/"), (root + "/" + w).strip("/")) for w in words)


def fate(f):
    """What may happen to one custom parameter, and whether that needs a yes. The same table as `kernel/own.rs`."""
    if not f["exists"]:
        return ("make" if f["wanted"] else "nothing"), False
    lost = f["moved"] and not f["survives"]
    if f["origin"] != "program":
        if not f["wanted"]:
            return ("release" if f["origin"] == "adopted" else "nothing"), False
        if not f["fits"]:
            return "refuse", False
        if f["origin"] == "person":
            return "adopt", True
    elif not f["wanted"]:
        return "remove", bool(f["moved"] or f["used"])
    # Only the operator that exports can give an export back, so nothing may take it away here.
    if f.get("exported") and (lost or not f["fits"]):
        return "refuse", False
    if not f["fits"]:
        return "remake", bool(lost or f["used"])
    return ("reset", True) if lost else ("keep", False)


def approval(what, component, name):
    """Text that a person approves for the parameter `name` of the component with this logical id."""
    return "%s:%s#%s" % ({"adopt": "adopt", "remove": "delete"}.get(what, "reset"), component, name)


def limits(k):
    """Lowest and highest number of a control as TouchDesigner gets them, and whether each one holds or is only the end of the slider."""
    d = k["default"] if isinstance(k["default"], list) else []
    return k.get("min", min(0.0, *d) if d else 0.0), k.get("max", max(1.0, *d) if d else 1.0), k.get("clamp", "min" in k), k.get("clamp", "max" in k)


def gift(g):
    """What happens to an operator that TouchDesigner put into a new component, and whether that needs a yes. The same table as `kernel/own.rs`."""
    if not g["asked"] and not g["leaves"]:
        return "stays", False
    if g["fresh"]:
        return "goes", False
    return ("goes", True) if g["untouched"] and not g["used"] else ("refuse", False)


def same_float(a, b):
    """True when `b` is `a` after storage as a single precision number."""
    try:
        return math.isfinite(b) and struct.unpack("f", struct.pack("f", a))[0] == struct.unpack("f", struct.pack("f", b))[0]
    except (OverflowError, struct.error, TypeError):
        return False


def make_token(kind):
    """The approval without which no operator of this class is made only to describe it."""
    return "create:" + kind


def load_token(path, sha):
    """What a person approves before the code in a file may run."""
    return "load:%s#%s" % (path, sha)


def loads(kind, field):
    """Whether TouchDesigner itself loads the file that this parameter names, as a component with everything in it."""
    return field == "externaltox" and kind.endswith("COMP") or kind == "engineCOMP" and field == "file"


def unchecked(kind, logical, field, v):
    """What a person approves before TouchDesigner loads a file of its own computer, whose content nobody checked. None if it loads nothing."""
    if not loads(kind, field) or v.get("mode") == "default":
        return None
    if v.get("mode") != "constant":
        return "load:%s.%s#unchecked" % (logical, field)
    text = v.get("value")
    return "load:%s#unchecked" % text if isinstance(text, str) and text.strip() else None


# Stands for the readers of a parameter in a project that is too large to search. It counts as one.
UNKNOWN = "unknown operators, because the project is too large to search"
TEXTS = ("ParStr", "ParFile", "ParFileSave", "ParFolder", "ParStrMenu")


def carries(have, to):
    """Whether a parameter of a component goes over to another version of its file: `yes`, `no` or `gone`. The same table as `carries` in
    `plan/replace.rs`. `have` holds type, style and driver; without a driver only the kind counts. `to` is the new parameter or None."""
    if to is None:
        return "gone"
    a, b, d = have["type"], to["type"], have.get("driver")
    if a != b and (a, b) != ("ParInt", "ParFloat") and not (a in TEXTS and b in TEXTS):
        return "no"
    family = lambda s: s.replace("Multi", "")  # noqa: E731
    if b == "ParOP" and family(to["style"]) not in ("OP", family(have["style"])):
        return "no"
    if d is None or d["mode"] != "constant":
        return "yes"
    v = d["value"]
    if b == "ParMenu":
        return "yes" if v in (to.get("menu") or []) else "no"
    if b in ("ParInt", "ParFloat"):
        low, high = to.get("range") or (None, None)
        return "no" if low is not None and v < low or high is not None and v > high else "yes"
    if b == "ParOP" and have["style"].endswith("Multi") and not to["style"].endswith("Multi"):
        return "yes" if len(str(v).split()) < 2 else "no"
    return "yes"


def tox(text):
    """The checked parts of the field `@tox`, or ValueError."""
    try:
        v = json.loads(text)
        good = isinstance(v, dict) and set(v) == {"base", "path", "sha256"} and all(isinstance(x, str) for x in v.values())
        good = good and re.fullmatch(r"[a-z]\w*COMP", v["base"], re.ASCII) and re.fullmatch(r"[0-9a-f]{64}", v["sha256"]) and 0 < len(v["path"]) < 1000
    except (TypeError, ValueError):
        good = False
    if not good:
        raise ValueError("not a component file that this bridge knows")
    return v


def first_users(users, name):
    return [UNKNOWN] if users is None else sorted(users.get(name, ()))[:5]


def loss(how, logical, name):
    return "%s:%s#%s" % ("delete" if how == "gone" else "reset", logical, name)
