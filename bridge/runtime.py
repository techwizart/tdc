"""One running bridge per TouchDesigner process: settings, journal, dispatcher, listener and session."""
import base64
import dataclasses
import hashlib
import os
import secrets
import sys
import threading
import time

from . import PROTOCOL, VERSION, apply, introspect, journal, networks, protocol, reading, rules, server, settings, snapshot, trial
from .dispatcher import Dispatcher

# Survives a reload of the modules, so that a second start finds and stops the first.
SLOT = "_tdl_bridge_runtime"


def running():
    return getattr(sys, SLOT, None)


def stop():
    r = running()
    if r is not None:
        r.close()


def session_for(comp):
    """The same name for as long as this component object lives in this process."""
    memory = getattr(sys, SLOT + "_session", None)
    if memory is not None:
        name, anchor, number = memory
        try:
            if anchor.valid and anchor.id == number and comp.id == number:
                return name
        except Exception:  # noqa: BLE001 - a reference into a closed project
            pass
    name = "td-" + secrets.token_hex(8)
    setattr(sys, SLOT + "_session", (name, comp, comp.id))
    return name


class Runtime:
    def __init__(self, td, comp, values, state=None):
        if not td.isMainThread():
            raise RuntimeError("start the bridge on the main thread")
        stop()
        self.settings, self.state = values, state or settings.state_dir()
        self.lines, self._log_lock = [], threading.Lock()
        # Projects and roots that clients asked for, for the local console.
        self.scopes = {}
        token = values.token()
        self.host = introspect.Host(td, comp, session_for(comp))
        self.facts = self.host.facts()
        self.journal = journal.Journal(os.path.join(self.state, "journal.sqlite"))
        self.dispatcher = Dispatcher(values.limits["queue"], td.isMainThread)
        self.applier = apply.Applier(self.host, values, self.journal)
        self.trials = trial.Trials(self.host, self.log)
        self.started = time.time()
        calls = {
            "tdl_hello": self._hello,
            "tdl_snapshot": self._snapshot,
            "tdl_apply": self._apply,
            "tdl_pulse": self._pulse,
            "tdl_status": self._status,
            "tdl_classes": self._classes,
            "tdl_asset": self._asset,
            "tdl_component": self._component,
            "tdl_observe": self._observe,
            "tdl_trial": self._trial,
            "tdl_end_trial": self._end_trial,
            "tdl_ownership": self._ownership,
            "tdl_layout": self._layout,
            "tdl_networks": self._networks,
            "tdl_move": self._move,
        }
        try:
            self.listener = server.Listener(values, token, protocol.Service(calls), self.log)
        except Exception:
            self.journal.close()
            raise
        setattr(sys, SLOT, self)
        mode = "a shared token over plain HTTP" if token else "no authentication"
        self.log("listening on http://%s%s with %s" % (self.listener.authority, server.PATH, mode))

    def log(self, text):
        line = "%s %s" % (time.strftime("%Y-%m-%d %H:%M:%S"), text)
        with self._log_lock:
            self.lines = self.lines[-199:] + [line]
            try:
                path = os.path.join(self.state, "bridge.log")
                if os.path.exists(path) and os.path.getsize(path) > 1 << 20:
                    os.replace(path, path + ".1")
                with open(path, "a", encoding="utf-8") as f:
                    f.write(line + "\n")
            except OSError:
                pass

    def pump(self):
        """Called by the callback of the bridge component, once per frame, on the main thread."""
        self.trials.expire()
        return self.dispatcher.pump()

    def _on_main(self, work):
        return self.dispatcher.submit(work, self.settings.limits["request_ms"] / 1000)

    def _scope(self, a):
        try:
            s = settings.Scope(a["project"], a["root"])
        except settings.SettingsError as e:
            raise protocol.ToolError(str(e)) from None
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended; connect again")
        self.scopes[(s.project, s.root)] = s
        return s

    # ---- tools

    def _hello(self, a):
        protocol.hello(a)

        facts = self._on_main(self.host.facts)
        return {
            "protocol": PROTOCOL,
            "session": self.host.session,
            "build": facts["build"],
            "platform": facts["platform"],
            "modeled": facts["modeled"],
            "capabilities": {"conditional_write": True, "object_identity": True, "status": True},
            "bridge": {
                "version": VERSION, "authentication": "token" if self.settings.token_env else "none", "listen": self.listener.authority,
                "dispatcher": self.dispatcher.health(), "limits": self.settings.limits,
            },  # fmt: skip
        }

    def _snapshot(self, a):
        s = self._scope(a)
        if a.get("opened"):
            if not all(isinstance(n, str) and settings.valid_path(n) for n in a["opened"]):
                raise protocol.ToolError("`opened` names components of the root")
            s = dataclasses.replace(s, opened=tuple(a["opened"]))

        def work():
            # A plan must never take a value of a moment for one of a person.
            self.trials.end_at(s.root, "request")
            problem = self.host.root_problem(s)
            if problem:
                raise protocol.ToolError("%s %s" % (s.root, problem))
            return snapshot.build(self.host, s, self.settings.limits).snapshot

        return self._on_main(work)

    def _apply(self, a):
        def work():
            self.trials.end_at(a["root"], "request")
            r = self.applier.run(a)
            self.log("request %s: %s, %d operations" % (a["request_id"][:128], r["outcome"], len(r["results"])))
            return r

        try:
            return self._on_main(work)
        except apply.Unresolved as e:
            raise protocol.ToolError(str(e)) from None

    def _pulse(self, a):
        s = self._scope(a)

        def work():
            self.trials.end_at(s.root, "request")
            r = self.applier.pulse(s, a)
            self.log("request %s: pulse %s.%s%s" % (a["request_id"], a["name"], a["param"], ", known already" if r.get("repeated") else ""))
            return r

        try:
            return self._on_main(work)
        except (apply.Unresolved, apply.Denied) as e:
            raise protocol.ToolError(str(e)) from None

    def _status(self, a):
        # The journal is the arbiter between a late write and this answer, so no trip to the main thread is needed.
        if not all(protocol.session_name(a[k]) for k in ("request_id", "session", "plan_hash")):
            raise protocol.ToolError("malformed request")
        state, more = self.journal.status(self.host.session, a["session"], a["request_id"], a["plan_hash"])
        return dict({"request_id": a["request_id"], "plan_hash": a["plan_hash"], "status": state}, **more)

    def _observe(self, a):
        s = self._scope(a)
        names, samples = a["names"], a.get("samples", 0)
        if not 1 <= len(names) <= 16 or not all(isinstance(n, str) and (n == introspect.ROOT or settings.valid_path(n)) for n in names) or not 0 <= samples <= 64:
            raise protocol.ToolError("name 1 to 16 operators and at most 64 samples")

        def counts():
            root = self.host.root(s)
            found = [root if n == introspect.ROOT or root is None else root.op(n) for n in names]
            return [o and reading.count(self.host, o) for o in found]

        def work():
            # What the bridge does itself may take a frame or more. Whoever compares two answers leaves it out by the counts before and after it.
            before = counts()
            view = snapshot.build(self.host, s, self.settings.limits)
            for n in names:
                if n not in view.objects:
                    raise protocol.ToolError("no operator %s in %s" % (n, s.root))
                if a.get("cook") and view.objects[n]["logical_id"] is None:
                    raise protocol.ToolError("%s is not managed by this project, so it is not cooked on request" % n)
            rows = [self.host.look(s, n, samples, bool(a.get("cook")), bool(a.get("preview"))) for n in names]
            for row, first, last in zip(rows, before, counts()):
                row["clock"] = {"before": first, "after": last}
            # Whether the controls hold values of a moment right now, and whose.
            tried = [t.key for t in self.trials.active.values() if t.root == s.root]
            return dict({"operators": rows}, **({"trial_id": tried[0]} if tried else {}))

        return dict({"session": self.host.session, "root": s.root}, **self._on_main(work))

    def _trial(self, a):
        s, lease = self._scope(a), a["lease_ms"]
        fine = lambda v: isinstance(v, dict) and set(v) == {"name", "param", "value"} and all(isinstance(x, str) for x in v.values())  # noqa: E731
        if not protocol.session_name(a["trial"]) or not 0 < lease <= trial.LEASE_MS or not 0 < len(a["values"]) <= trial.MOST or not all(map(fine, a["values"])):
            raise protocol.ToolError("a trial needs an id, at most %d seconds, and 1 to %d values" % (trial.LEASE_MS // 1000, trial.MOST))

        def work():
            try:
                view = snapshot.build(self.host, s, self.settings.limits)
                return self.trials.start(s, view, a["trial"], [(v["name"], v["param"], v["value"]) for v in a["values"]], lease)
            except introspect.HostError as e:
                raise protocol.ToolError(str(e)) from None

        return self._on_main(work)

    def _end_trial(self, a):
        self._scope(a)
        return self._on_main(lambda: self.trials.end(a["trial"]))

    def _classes(self, a):
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended")
        names = a.get("names")
        if names is None:
            return self._on_main(lambda: self.host.classes(self.settings.limits["scan_operators"]))
        if not 1 <= len(names) <= 16 or not all(isinstance(n, str) and settings.valid_name(n) for n in names):
            raise protocol.ToolError("name 1 to 16 classes")

        # `tdl` says yes for what its rules call harmless, and otherwise only if a person did.
        missing = [t for t in map(rules.make_token, names) if t not in a.get("approvals", [])]
        if missing:
            raise protocol.ToolError("making an operator to describe it needs an approval, here %s" % ", ".join(missing))
        detail = bool(a.get("detail"))
        look = self.host.detail if detail else self.host.describe

        def work():
            found, failed, end = {}, {}, time.monotonic() + self.settings.limits["detail_ms"] / 1000
            for i, n in enumerate(names):
                # The first one is always described, so whoever asks again for the rest comes to an end.
                if detail and i and time.monotonic() >= end:
                    return {"classes": found, "failed": failed, "left": names[i:]}
                self.log("makes %s to describe it" % n)
                try:
                    found[n] = look(n)
                except introspect.HostError as e:
                    failed[n] = str(e)
            return dict({"classes": found, "failed": failed}, **({"left": []} if detail else {}))

        return self._on_main(work)

    def _asset(self, a):
        """Keeps a file for a later request. Nothing is loaded here."""
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended")
        try:
            data = base64.b64decode(a["data"], validate=True)
        except (ValueError, TypeError):
            raise protocol.ToolError("the file is not valid base64") from None
        if hashlib.sha256(data).hexdigest() != a["sha256"]:
            raise protocol.ToolError("the file does not have the hash that was announced")

        def work():
            try:
                self.host.keep(a["sha256"], data, self.settings.limits)
            except introspect.HostError as e:
                raise protocol.ToolError(str(e)) from None

        self._on_main(work)
        return {"sha256": a["sha256"], "bytes": len(data)}

    def _component(self, a):
        """Loads a file that was given before into the throw-away component and describes what came. Its code may run, so it needs a yes."""
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended")
        if a["approval"] != rules.load_token(a["path"], a["sha256"]):
            raise protocol.ToolError("loading %s is not approved" % a["path"])

        def work():
            self.log("loads %s (%s) to describe it" % (a["path"][:200], a["sha256"][:12]))
            try:
                return self.host.probe_tox(a["sha256"])["about"]
            except introspect.HostError as e:
                raise protocol.ToolError("%s: %s" % (a["path"], e)) from None
            finally:
                self.host.release(a["sha256"])

        return self._on_main(work)

    def _ownership(self, a):
        s = self._scope(a)

        def work():
            self.trials.end_at(s.root, "request")
            view, out = snapshot.build(self.host, s, self.settings.limits), {}
            names = view.names()
            for i, text in a["controls"].items():
                name = names.get(i) or (introspect.ROOT if i.count("/") == 1 and i.endswith("/@") else None)
                try:
                    out[i] = {} if name is None else self.host.ownership(s, name, text, view.controls)
                except (ValueError, TypeError) as e:
                    raise protocol.ToolError("%s: %s" % (i, e)) from None
            return {"components": out}

        return self._on_main(work)

    def _layout(self, a):
        s = self._scope(a)
        whole = lambda v, n: isinstance(v, list) and len(v) == n and all(type(x) is int and abs(x) < 10**6 for x in v)  # noqa: E731
        good = all(whole(p, 2) for p in a["positions"].values()) and all(
            isinstance(n, dict) and all(isinstance(n.get(k), str) for k in ("key", "title", "text")) and whole(n.get("box"), 4)
            and isinstance(n.get("in", ""), str)
            and isinstance(n.get("color"), list) and len(n["color"]) == 3 for n in a["notes"]
        )  # fmt: skip
        if not good:
            raise protocol.ToolError("malformed positions or notes")

        def work():
            self.trials.end_at(s.root, "request")
            problem = self.host.root_problem(s)
            if problem or self.host.root(s) is None:
                raise protocol.ToolError("%s %s" % (s.root, problem or "does not exist"))
            v = self.host.arrange(s, a["positions"], a["notes"])
            self.log("sorted %d operators, %d notes" % (v["moved"], v["notes"]))
            return v

        return self._on_main(work)

    def _networks(self, a):
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended")
        if not a["paths"] or not all(isinstance(p, str) and p.startswith("/") for p in a["paths"]):
            raise protocol.ToolError("`paths` names components, such as /project1")

        def work():
            try:
                return networks.read(self.host, a["paths"], self.settings.limits["networks_ms"])
            except introspect.HostError as e:
                raise protocol.ToolError(str(e)) from None

        return self._on_main(work)

    def _move(self, a):
        if a["session"] != self.host.session:
            raise protocol.ToolError("the session has ended")
        box = lambda v: isinstance(v, list) and len(v) == 4 and all(type(x) is int and abs(x) < 10**6 for x in v)  # noqa: E731
        rows = lambda v: isinstance(v, dict) and all(isinstance(r, list) and len(r) == 2 and box(r[0]) and box(r[1]) for r in v.values())  # noqa: E731
        if not all(p.startswith("/") and rows(v) for p, v in a["moves"].items()):
            raise protocol.ToolError("malformed moves")

        def work():
            for p in a["moves"]:
                self.trials.end_at(p, "request")
            v = networks.move(self.host, a["moves"])
            self.log("moved %d operators in %d networks" % (v["moved"], len(a["moves"])))
            return v

        return self._on_main(work)

    # ---- local console

    def report(self):
        """What a person needs to see on the Windows side. Holds no secret."""
        return {
            "version": VERSION, "listening": self.listener.alive(), "address": "http://%s%s" % (self.listener.authority, server.PATH),
            "authentication": "token" if self.settings.token_env else "none", "session": self.host.session, "facts": self.facts,
            "state": self.state, "dispatcher": self.dispatcher.health(), "counts": dict(self.listener.counts),
            "roots": sorted(s.root for s in self.scopes.values()),
            "recent_requests": self.journal.recent(5), "log": self.lines[-10:],
        }  # fmt: skip

    def close(self):
        self.trials.end_all("stop")
        self.dispatcher.close()
        self.listener.close()
        self.journal.close()
        if running() is self:
            setattr(sys, SLOT, None)

