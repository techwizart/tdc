"""MCP over JSON-RPC 2.0: a fixed set of tools, plain JSON replies, no server-side MCP session."""
import re

from . import PROTOCOL, VERSION, canon
from .dispatcher import Busy, Expired

VERSIONS = ("2025-06-18", "2025-03-26", "2024-11-05")
TEXT, OBJECT = {"type": "string"}, {"type": "object"}
TOOLS = {
    "tdl_hello": ("Protocol, session, build and capabilities. Reads only.", {"protocol": TEXT}, ["protocol"]),
    "tdl_snapshot": (
        "The managed root as tdl.snapshot/2. Evaluates and cooks nothing.",
        {"session": TEXT, "project": TEXT, "root": TEXT, "opened": {"type": "array", "items": TEXT, "maxItems": 1000}},
        ["session", "project", "root"],
    ),
    "tdl_apply": (
        "Executes one exact plan if every precondition still holds.",
        {
            "protocol": TEXT, "request_id": TEXT, "session": TEXT, "project": TEXT, "root": TEXT, "target": TEXT, "base_revision": TEXT,
            "plan_hash": TEXT, "plan": OBJECT,
        },
        ["protocol", "request_id", "session", "project", "root", "target", "base_revision", "plan_hash", "plan"],
    ),
    "tdl_pulse": (
        "Presses one pulse parameter of an operator of the project. The same request id never presses twice, also after a restart.",
        {"request_id": TEXT, "session": TEXT, "project": TEXT, "root": TEXT, "name": TEXT, "handle": TEXT, "param": TEXT},
        ["request_id", "session", "project", "root", "name", "handle", "param"],
    ),
    "tdl_status": (
        "Recorded outcome of a request. Never executes it.",
        {"request_id": TEXT, "session": TEXT, "plan_hash": TEXT},
        ["request_id", "session", "plan_hash"],
    ),
    "tdl_observe": (
        "Errors, cook facts and a few samples of named operators in the root.",
        {
            "session": TEXT, "project": TEXT, "root": TEXT, "names": {"type": "array", "items": TEXT, "maxItems": 16},
            "samples": {"type": "integer", "minimum": 0, "maximum": 64}, "cook": {"type": "boolean"}, "preview": {"type": "boolean"},
        },
        ["session", "project", "root", "names"],
    ),
    "tdl_trial": (
        "Gives controls of the project other values for a moment, all of them or none. The bridge gives the earlier ones back: with tdl_end_trial, before "
        "any other request that reads or writes this network, or after lease_ms.",
        {"session": TEXT, "project": TEXT, "root": TEXT, "trial": TEXT, "lease_ms": {"type": "integer"}, "values": {"type": "array", "items": OBJECT, "maxItems": 32}},
        ["session", "project", "root", "trial", "lease_ms", "values"],
    ),
    "tdl_end_trial": (
        "Gives the earlier values back and says what became of each control. May be repeated.",
        {"session": TEXT, "project": TEXT, "root": TEXT, "trial": TEXT},
        ["session", "project", "root", "trial"],
    ),
    "tdl_classes": (
        "Operator classes of this TouchDesigner. With names: parameters, menus and inputs of at most 16 of them, learned from throw-away operators. "
        "Each needs `create:CLASS` in approvals, because making some of them opens devices, uses the network or runs code. With detail: "
        "also what differs from one operator to the next; `left` names those for which the time was too short, to be asked for again.",
        {"session": TEXT, "names": {"type": "array", "items": TEXT, "maxItems": 16}, "detail": {"type": "boolean"}, "approvals": {"type": "array", "items": TEXT, "maxItems": 16}},
        ["session"],
    ),
    "tdl_asset": (
        "Gives the bridge a file, as base64 with its SHA-256. It is kept in memory for a later request and not loaded.",
        {"session": TEXT, "sha256": TEXT, "data": {"type": "string"}},
        ["session", "sha256", "data"],
    ),
    "tdl_component": (
        "Loads a .tox that was given with tdl_asset into a throw-away component and describes its parameters and connectors. Code in it may run, "
        "so the approval has to name the file and its hash.",
        {"session": TEXT, "path": TEXT, "sha256": TEXT, "approval": TEXT},
        ["session", "path", "sha256", "approval"],
    ),
    "tdl_ownership": (
        "Who made the custom parameters of components, and what a new list of controls would mean for them. Changes nothing.",
        {"session": TEXT, "project": TEXT, "root": TEXT, "controls": OBJECT},
        ["session", "project", "root", "controls"],
    ),
    "tdl_layout": (
        "Moves operators of the project in the network editor and replaces its notes. Calculated values do not change.",
        {"session": TEXT, "project": TEXT, "root": TEXT, "positions": OBJECT, "notes": {"type": "array", "items": OBJECT, "maxItems": 500}},
        ["session", "project", "root", "positions", "notes"],
    ),
    "tdl_networks": (
        "Operators of any components with places, wires and references, whoever made them. Evaluates and changes nothing. `left` names those for "
        "which the time was too short, to be asked for again.",
        {"session": TEXT, "paths": {"type": "array", "items": TEXT, "maxItems": 1000}},
        ["session", "paths"],
    ),
    "tdl_move": (
        "Moves operators in the network editor, whoever made them, if they still stand where the request says. Changes nothing else.",
        {"session": TEXT, "moves": OBJECT},
        ["session", "moves"],
    ),
}  # fmt: skip
_KINDS = {"string": str, "object": dict, "array": list, "integer": int, "boolean": bool}


class ToolError(Exception):
    """Shown to the client as a failed tool call."""


def schemas():
    return [
        {"name": n, "description": d, "inputSchema": {"type": "object", "properties": p, "required": r, "additionalProperties": False}}
        for n, (d, p, r) in TOOLS.items()
    ]


def _arguments(name, a):
    _, props, required = TOOLS[name]
    if not isinstance(a, dict):
        raise ToolError("%s needs an argument object" % name)
    for k in required:
        if k not in a:
            raise ToolError("%s needs `%s`" % (name, k))
    for k, v in a.items():
        if k not in props:
            raise ToolError("%s does not take `%s`" % (name, k))
        t = _KINDS[props[k]["type"]]
        if not isinstance(v, t) or t is int and isinstance(v, bool):
            raise ToolError("`%s` must be of type %s" % (k, props[k]["type"]))


class Service:
    """Answers one decoded message. `calls` maps a tool name to a function of its arguments."""

    def __init__(self, calls):
        self.calls = calls

    def answer(self, m):
        """Returns the reply, or None for a notification."""
        if not isinstance(m, dict) or m.get("jsonrpc") != "2.0" or not isinstance(m.get("method"), str):
            return self._error(None, -32600, "not a JSON-RPC 2.0 request")
        if "id" not in m:
            return None
        i = m["id"]
        if isinstance(i, bool) or not isinstance(i, (int, str)):
            return self._error(None, -32600, "the request id must be a number or a string")
        params = m.get("params", {})
        if not isinstance(params, dict):
            return self._error(i, -32602, "params must be an object")
        if m["method"] == "initialize":
            asked = params.get("protocolVersion")
            return self._ok(
                i,
                {
                    "protocolVersion": asked if asked in VERSIONS else VERSIONS[0],
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "tdl bridge", "version": VERSION},
                },
            )
        if m["method"] == "ping":
            return self._ok(i, {})
        if m["method"] == "tools/list":
            return self._ok(i, {"tools": schemas()})
        if m["method"] != "tools/call":
            return self._error(i, -32601, "method not found")
        name = params.get("name")
        if not isinstance(name, str) or name not in TOOLS:
            return self._error(i, -32602, "unknown tool")
        try:
            a = params.get("arguments", {})
            _arguments(name, a)
            v = self.calls[name](a)
            return self._ok(i, {"content": [{"type": "text", "text": canon.dumps(v)}], "structuredContent": v, "isError": False})
        except ToolError as e:
            text = str(e)
        except Busy:
            text = "the bridge is busy or stopping; nothing was started"
        except Expired as e:
            text = (
                "TouchDesigner is still working on this request; ask for its status"
                if e.started
                else "TouchDesigner did not take the request in time; it was canceled. Is the bridge enabled and TouchDesigner responsive?"
            )
        except Exception as e:  # noqa: BLE001 - the client must see a failure, not a closed connection
            text = "%s: %s" % (type(e).__name__, str(e)[:300])
        return self._ok(i, {"content": [{"type": "text", "text": text}], "isError": True})

    @staticmethod
    def _ok(i, result):
        return {"jsonrpc": "2.0", "id": i, "result": result}

    @staticmethod
    def _error(i, code, message):
        return {"jsonrpc": "2.0", "id": i, "error": {"code": code, "message": message}}


def hello(a):
    if a["protocol"] != PROTOCOL:
        raise ToolError("this bridge has version %s and speaks %s" % (VERSION, PROTOCOL))


def session_name(text):
    return re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", text) is not None
