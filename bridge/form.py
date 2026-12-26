"""The form of a plan: which keys it has, what its logical ids and values mean as names, drivers and wires of this host, and the checked plan that
`feasible` hands to `execute`."""
import ast
import dataclasses
import posixpath
import re

from . import canon
from .rules import FLAG, ROOT
from .settings import Scope, folder, valid_path

PLAN = "tdl.plan/1"
EXTERNAL = "external:"
PLAN_KEYS = {
    "format": str, "root": str, "project": str, "session": str, "build": str, "target": str, "policy": str, "base_revision": str,
    "synthetic_identity": bool, "root_object": (dict, type(None)), "intent": str, "operations": list, "preconditions": dict, "state": dict,
    "approvals_required": list, "approvals": list, "pulses": list, "notes": list, "result": dict, "removed": list,
}  # fmt: skip
OP_KEYS = {
    "AdoptNode": {"id": str, "expected_type": str, "name": str, "handle": (str, type(None))},
    "CreateNode": {"id": str, "name": str, "expected_type": str, "position": list, "inputs": list, "params": dict, "content": (str, type(None))},
    "RenameNode": {"id": str, "expected_type": str, "before": str, "after": str},
    "SetParam": {"id": str, "expected_type": str, "field": str, "mode": str, "before": object, "after": object},
    "SetInput": {"id": str, "expected_type": str, "slot": int, "before": object, "after": object},
    "SetContent": {"id": str, "expected_type": str, "before": (str, type(None)), "after": str},
    "DeleteNode": {"id": str, "expected_type": str, "name": str},
}  # fmt: skip


def _refuse(self, *a, **k):
    raise TypeError("a checked plan does not change")


class FixedObject(dict):
    """A JSON object that nobody can change. Still a `dict`, so its canonical text, a receipt and a message with it are those of the original."""

    __slots__ = ()
    __setitem__ = __delitem__ = __ior__ = clear = pop = popitem = setdefault = update = _refuse


class FixedList(list):
    """The same for a JSON array."""

    __slots__ = ()
    __setitem__ = __delitem__ = __iadd__ = __imul__ = append = clear = extend = insert = pop = remove = reverse = sort = _refuse


def fixed(v):
    """A copy of a JSON value that nobody can change, at any depth."""
    if isinstance(v, dict):
        return FixedObject((k, fixed(x)) for k, x in v.items())
    if isinstance(v, (list, tuple)):
        return FixedList(map(fixed, v))
    return v


@dataclasses.dataclass(frozen=True)
class Step:
    """One operation with what the write needs for it."""

    # The operation as the plan has it.
    op: FixedObject
    # CreateNode: drivers of this host by field.
    params: FixedObject = dataclasses.field(default_factory=FixedObject)
    # SetParam: the driver of this host.
    driver: FixedObject | None = None
    # CreateNode: all wires by slot. SetInput: the same, as they are after this step.
    inputs: FixedList = dataclasses.field(default_factory=FixedList)


@dataclasses.dataclass(frozen=True)
class PreparedPlan:
    """A plan that passed every check: all that the write, the read-back and the receipt need to know about it. It shares nothing that can change with
    the request or with the check that made it."""

    scope: Scope
    # In the order of the plan. The index of a step is its index in the receipt and in the journal.
    steps: tuple[Step, ...]
    # The promised fields by logical id, and the logical ids that must be gone.
    result: FixedObject
    removed: FixedList
    # Names and handles of the operators of the program before the write, by logical id.
    names: FixedObject
    handles: FixedObject
    # Logical ids of the components that get another file.
    replaced: frozenset
    # What a person said yes to. A new version of a file asks once more at the moment of the loss.
    approvals: frozenset
    # Hashes of the files that the plan uses. They may go after the write.
    files: frozenset
    # Operators that the plan does not name, as `bystanders` tells them, to see what else changed.
    bystanders: FixedObject


def bystanders(objects, touched):
    """What must stay of the operators whose logical ids are not `touched`: canonical text by name."""
    keys = ("handle", "class", "params", "content", "flags")
    return FixedObject((n, canon.canonical({k: o[k] for k in keys if k in o})) for n, o in objects.items() if o["logical_id"] not in touched)


def relative(at, name):
    """How the operator named `at` calls another one, both named from the root."""
    return name if name.startswith("/") or not folder(at) else posixpath.relpath("/" + name, "/" + folder(at))


def call(at, name):
    """How code in the operator named `at` calls another one. A component around it is its parent. The same as `graph::call`."""
    up = at.count("/") + 1 if name == ROOT else at.count("/") - name.count("/") if at.startswith(name + "/") else 0
    return "op('%s')" % relative(at, name) if not up else "parent()" if up == 1 else "parent(%d)" % up


def bound(root, at, text):
    """The operator, named from the root, and the parameter that the text of a bind names. None for a text that does not name one parameter of an
    operator. The same as `snapshot::bind`; tests/fixtures/bridge/binds.json holds cases for both."""
    op, dot, param = str(text).partition(".par.")
    if not dot or not re.fullmatch(r"[A-Za-z0-9]+", param):
        return None
    up = re.fullmatch(r"parent\((?:\+?0*([0-9]{1,9}))?\)", op)
    if up:
        parts, n = at.split("/"), int(up[1] or 1)
        return ("/".join(parts[:-n]) or ROOT, param) if 0 < n <= len(parts) else None
    if not (op.startswith("op('") and op.endswith("')") and len(op) > 5):
        return None
    name = _called(at, op[4:-2])
    if name.startswith(root + "/"):
        name = name[len(root) + 1:]
    return (name, param) if valid_path(name[1:] if name.startswith("/") else name) else None


def _called(at, text):
    """Inverse of `relative`. A name that leaves the root stays as it is."""
    if text.startswith("/"):
        return text
    parts = [p for p in folder(at).split("/") if p]
    for p in text.split("/"):
        if p != "..":
            parts.append(p)
        elif parts:
            parts.pop()
        else:
            return text
    return "/".join(parts)


class Denied(Exception):
    """A request that must not run. `code` is a diagnostic code of the client."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def check_shape(v, keys, where, optional=()):
    if not isinstance(v, dict):
        raise Denied("E701", "%s is not an object" % where)
    for k, t in keys.items():
        if k not in v or not isinstance(v[k], t) or t is int and isinstance(v[k], bool):
            raise Denied("E701", "%s has no usable `%s`" % (where, k))
    unknown = set(v) - set(keys) - set(optional)
    if unknown:
        raise Denied("E701", "%s has the unknown field `%s`" % (where, sorted(unknown)[0]))


def writable(param, style, driver):
    """What this host can write at all: constants, defaults, expressions and binds. Events are not values."""
    mode, text = driver.get("mode"), driver.get("expr")
    if style in ("Pulse", "Header"):
        raise Denied("E610", "`%s` is an event; events are never sent by a plan" % param)
    if style == "Sequence" and mode != "default":
        raise Denied("E302", "`%s` counts the numbered blocks, which is done for you; write only the blocks" % param)
    if mode == "export":
        raise Denied("E702", "TouchDesigner has no parameter assignment for a channel export (`%s`); read the channel in an expression" % param)
    if mode not in ("constant", "default", "expression", "bind"):
        raise Denied("E702", "`%s` has a driver that this host cannot write: %s" % (param, mode))
    if mode in ("expression", "bind"):
        try:
            ast.parse(text, mode="eval")
        except (SyntaxError, ValueError, TypeError, RecursionError, MemoryError):
            raise Denied("E210", "`%s` does not get a valid expression: %r" % (param, text)) from None


def join(mode, p):
    """Driver value from the two halves of a SetParam operation, as in `plan.rs`."""
    if mode == "constant":
        return {"mode": mode, "value": p}
    if mode == "references":
        return {"mode": mode, "targets": p}
    if mode == "reference":
        return {"mode": mode, "target": p}
    if mode == "expression":
        return {"mode": mode, "expr": p}
    if mode == "bind":
        return {"mode": mode, "target": p["target"], "param": p["param"]} if isinstance(p, dict) and set(p) == {"target", "param"} else {"mode": "?"}
    if mode == "export":
        return {"mode": mode, "source": p.get("source"), "channel": p.get("channel")} if isinstance(p, dict) else {"mode": "?"}
    if mode == "opaque":
        return {"mode": mode, "raw": p}
    return {"mode": mode}


def name_of(names, i):
    if isinstance(i, str) and i.startswith(EXTERNAL):
        return i[len(EXTERNAL):]
    if not isinstance(i, str) or i not in names:
        raise Denied("E701", "the plan refers to %r, which it does not define" % (i,))
    return names[i]


def physical(v, names, at):
    """Host form of a logical driver of the operator named `at`, as `snapshot::physical_at` prints it."""
    mode = v.get("mode") if isinstance(v, dict) else None
    if mode == "reference":
        return {"mode": "constant", "value": name_of(names, v.get("target"))}
    if mode == "references":
        if not isinstance(v.get("targets"), list) or not 1 < len(v["targets"]) <= 1000:
            raise Denied("E701", "malformed list of operators %r" % (v,))
        return {"mode": "constant", "value": " ".join(name_of(names, t) for t in v["targets"])}
    if mode == "bind":
        return {"mode": "bind", "expr": "%s.par.%s" % (call(at, name_of(names, v.get("target"))), v.get("param"))}
    if mode == "export":
        return {"mode": "export", "source": name_of(names, v.get("source")), "channel": v.get("channel")}
    if mode == "opaque":
        return v.get("raw")
    return v


def wire(v, names):
    if v is None:
        return None
    if not isinstance(v, dict) or set(v) != {"src", "out"} or type(v["out"]) is not int or not 0 <= v["out"] < 1000:
        raise Denied("E701", "malformed wire %r" % (v,))
    return {"src": name_of(names, v["src"]), "out": v["out"]}


def _plain(scope, v):
    """Operator paths inside the root read as plain names."""
    if isinstance(v, dict) and v.get("mode") == "constant" and isinstance(v.get("value"), str) and v["value"].startswith(scope.root + "/"):
        return {"mode": "constant", "value": v["value"][len(scope.root) + 1:]}
    return v


def _words(scope, v):
    """The operators of a list, however a person typed the spaces and paths."""
    at = scope.root + "/"
    text = v.get("value") if isinstance(v, dict) and v.get("mode") == "constant" else None
    return [w[len(at):] if w.startswith(at) else w for w in text.split()] if isinstance(text, str) else None


def holds(scope, obj, key, want, names):
    """Whether a field of an observed operator equals a logical value of the plan."""
    if key == "class" or key == "name":
        return canon.same(obj[key], want)
    if key == "content":
        return canon.same(obj["content"], want)
    if key.startswith("in."):
        slot = int(key[3:])
        have = obj["inputs"][slot] if slot < len(obj["inputs"]) else None
        return canon.same(have, wire(want, names))
    have = obj["params"].get(key[4:])
    shown = dict(obj.get("flags", {}), **obj.get("looks", {}))
    if have is None and key[4:].startswith(FLAG) and key[4 + len(FLAG):] in shown:
        have = {"mode": "constant", "value": shown[key[4 + len(FLAG):]]}
    if have is None:
        have = {"mode": "default"} if obj["defaults_observed"] else None
    planned = physical(want, names, obj["name"])
    if isinstance(want, dict) and want.get("mode") == "references":
        return _words(scope, have) == _words(scope, planned)
    if isinstance(have, dict) and isinstance(planned, dict) and have.get("mode") == planned.get("mode") == "bind":
        # A person or TouchDesigner may call the same operator in another way.
        one, other = (bound(scope.root, obj["name"], v.get("expr")) for v in (have, planned))
        if one is not None or other is not None:
            return one == other
    return canon.same(_plain(scope, have), _plain(scope, planned))


def values(fields):
    """Parameters among the promised fields of an operator, without switches and states."""
    return {k: v for k, v in (fields or {}).items() if k.startswith("par.") and not k.startswith("par.@")}
