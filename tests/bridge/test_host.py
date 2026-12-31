"""The parts of the bridge that need no client: files, limits, threads, raw HTTP and the installer."""
import contextlib
import io
import itertools
import json
import os
import socket
import sqlite3
import sys
import tempfile
import threading
import time
import types
import unittest
from unittest import mock

from rig import ADDRESS, PROJECT, ROOT, SANDBOX, Rig, fake_td, free_port, install, manage, quiet, td  # isort: skip
from bridge import apply, canon, dispatcher, feasible, form, introspect, journal, reading, rules, settings, uses

FIXTURES = os.path.join(ROOT, "tests", "fixtures", "bridge")


class Canonical(unittest.TestCase):
    def test_shared_vectors(self):
        with open(os.path.join(FIXTURES, "canonical.json"), encoding="utf-8") as f:
            rows = json.load(f)
        self.assertGreater(len(rows), 20)
        for r in rows:
            v = canon.loads(r["text"])
            self.assertEqual(canon.canonical(v), r["canonical"], r["text"])
            self.assertEqual(canon.digest(v), r["sha256"], r["text"])

    def test_the_table_of_ownership(self):
        with open(os.path.join(ROOT, "tests", "fixtures", "bridge", "ownership.json"), encoding="utf-8") as f:
            for facts, what, asks in json.load(f):
                self.assertEqual(rules.fate(facts), (what, asks), facts)

    def test_the_table_of_gifts(self):
        with open(os.path.join(ROOT, "tests", "fixtures", "bridge", "gifts.json"), encoding="utf-8") as f:
            for facts, what, asks in json.load(f):
                self.assertEqual(rules.gift(facts), (what, asks), facts)

    def test_the_table_of_new_versions(self):
        with open(os.path.join(ROOT, "tests", "fixtures", "bridge", "carries.json"), encoding="utf-8") as f:
            for have, to, how in json.load(f):
                self.assertEqual(rules.carries(have, to), how, (have, to))

    def test_the_table_of_binds(self):
        with open(os.path.join(ROOT, "tests", "fixtures", "bridge", "binds.json"), encoding="utf-8") as f:
            for at, text, want in json.load(f):
                self.assertEqual(form.bound("/project1/tdl_sandbox", at, text), want and tuple(want), (at, text))

    def fixture(self, name):
        with open(os.path.join(FIXTURES, name + ".json"), encoding="utf-8") as f:
            return json.load(f)

    def test_the_table_of_paths(self):
        rows = self.fixture("paths")
        for name, f in (("relative", rules.relative), ("resolve", rules.resolve), ("call", form.call)):
            for at, x, want in rows[name]:
                self.assertEqual(f(at, x), want, (name, at, x))
        for at, name, text in rows["relative"]:
            self.assertEqual(rules.resolve(at, text), name)
        for name, f in (("inward", rules.inward), ("outward", rules.outward)):
            for at, x, want in rows[name]:
                self.assertEqual(f("/project1/x", at, x), want, (name, at, x))

    def test_a_use_is_found_by_the_same_paths(self):
        """A word names what TouchDesigner finds there. Patterns and unknown names below a known one count as uses, too."""
        root = types.SimpleNamespace(path="/project1/x", name="x")
        names = ["a", "box", "box/in", "box/b1"]
        for at, text, want in (
            ("/project1/x/box/in", "..", ["box"]), ("/project1/x/box/in", ".", ["box/in"]), ("/project1/x/box/in", "../..", []), ("/project1/x/box/in", "../a", ["a"]),
            ("/project1/x/box/in", "b1", ["box/b1"]), ("/project1/x/a", "..", []), ("/project1/x/a", "box/new", ["box"]), ("/project1/x/a", "./box", ["a"]), ("/project1/x/box", "./in", ["box/in"]), ("/project1/x/box/in", "./..", ["box"]), ("/project1/x/a", "box//in", ["box/in"]),
            ("/project1/mine", "x/a", ["a"]), ("/project1/mine", "..", []), ("/project1/mine", "../project1/x/a", ["a"]), ("/project1/mine", "../../..", []),
            ("/project1/mine", "/project1/x/box/../a", ["a"]), ("/project1/mine", "/project1/./x//box/in/", ["box/in"]), ("/project1/mine", "/../project1/x/a", []), ("/project1/mine", "x/a*", ["a"]), ("/project1/mine", "x/[z]*", names), ("/project1/mine", "a", []),
        ):  # fmt: skip
            self.assertEqual(uses._named(text, at, root, names), set(want), (at, text))

    def test_the_table_of_controls(self):
        v, plain = self.fixture("controls"), {"kind": "toggle", "label": "x", "default": True}
        most = v["limits"]
        self.assertEqual((most["text"], most["name"], most["controls"], most["rows"], most["most"]), (rules.TEXT, rules.NAME, rules.LIST, rules.ROWS, rules.MOST))
        letters = lambda i: "".join(chr(97 + int(c)) for c in str(i))  # noqa: E731
        many = lambda n, first="A": [dict(plain, name=first + letters(i)) for i in range(n)]  # noqa: E731
        edges = {
            "text": lambda n: [dict(plain, name="A", help="ä" * n)], "name": lambda n: [dict(plain, name="A" + "a" * (n - 1))], "controls": many,
            "rows": lambda n: [{"name": "Q", "label": "Q", "kind": "sequence", "default": 1, "rows": many(n, "a")}],
        }  # fmt: skip
        good = v["good"] + [f(most[k]) for k, f in edges.items()]
        bad = v["bad"] + [f(most[k] + 1) for k, f in edges.items()]
        for rows in good:
            self.assertEqual(rules.controls(json.dumps(rows)), rows)
        for rows in bad:
            self.assertRaises(ValueError, rules.controls, json.dumps(rows))
        for name, kind in v["names"]:
            self.assertEqual((rules.described(v["list"], name) or {}).get("kind"), kind, name)

    def test_the_table_of_values(self):
        kinds = {"float": "number"}
        for kind, x, want in self.fixture("values"):
            # Only a TDXN document writes a switch as a number. A plan always has true or false.
            self.assertEqual(feasible.takes({"kind": kinds.get(kind, kind), "menu": None}, x), want is True, (kind, x))

    def test_constants_are_those_of_the_contracts(self):
        """The bridge runs without the files of the compiler, so it repeats a few facts."""
        with open(os.path.join(ROOT, "schemas", "contracts.json"), encoding="utf-8") as f:
            c = json.load(f)
        self.assertEqual(set(rules.DELAYS), {k for d in c["delays"] if d.get("wires") for k in d["classes"]})
        self.assertEqual(set(rules.PERSONAL), {f["attribute"] for f in c["flags"] if f.get("personal")})
        self.assertEqual(set(rules.SWITCHES + rules.LOOKS), {f["attribute"] for f in c["flags"]})
        self.assertEqual(set(rules.LOOKS), {f["attribute"] for f in c["flags"] if f.get("text")})
        for kind, k in fake_td.CLASSES.items():
            for field in k["params"]:
                said = any(field in r["params"] and (kind in r["classes"] or k["family"] in r["classes"]) for r in c["loads"])
                self.assertEqual(rules.loads(kind, field), said, (kind, field))

    def test_names_in_a_list_survive_the_way_out_and_in(self):
        root, words = "/project1/x", ["a", "stage/b", "stage/deep/c", "stage/deep/d"]
        for home in ("/project1/x", "/project1/x/stage", "/project1/x/stage/deep"):
            o = home + "/o"
            for n in range(1, 5):
                for row in itertools.permutations(words, n):
                    text = " ".join(row)
                    self.assertEqual(rules.inward(root, o, rules.outward(root, o, text)), text, home)
            # A person may type full paths, alone or between names.
            near = rules.outward(root, o, "stage/b")
            self.assertEqual(rules.inward(root, o, "/project1/x/a %s /other/y" % near), "a stage/b /other/y" if home != "/project1/x" else "/project1/x/a stage/b /other/y")
            # Patterns and everything else stay what they are.
            for text in ("geo* ^geo7", "a b*", "", "/other/x"):
                self.assertEqual((rules.outward(root, o, text), rules.inward(root, o, text)), (text, text))

    def test_ambiguous_json_is_rejected(self):
        bad = [
            b'{"a":1,"a":2}', b'{"x":{"b":1,"\\u0062":2}}', b"[NaN]", b"[Infinity]", b"[-Infinity]", b"[1e999]", b'"\\ud800"', b'{"\\udc00":1}',
            b"\xff", b"", b"{}{}", b"[1,]", b"[" * 65 + b"]" * 65, b"[" * 100000, b"9" * 5000, b"01", b"'a'",
        ]  # fmt: skip
        for x in bad:
            with self.assertRaises(canon.Bad, msg=x[:40]):
                canon.loads(x)
        self.assertEqual(canon.loads(b"[" * 64 + b"]" * 64)[0].__class__, list)
        self.assertEqual(canon.loads(b'"[[{{\\"["'), '[[{{"[')
        self.assertFalse(canon.same({"a": None}, {}))
        self.assertTrue(canon.same(2, 2.0))
        self.assertFalse(canon.same(1, True))


class Settings(unittest.TestCase):
    def test_defaults(self):
        v = settings.Settings({"Address": "127.0.0.1"})
        self.assertEqual((v.port, v.token_env, v.token({}), v.active), (9876, None, None, True))
        self.assertTrue(settings.address(settings.automatic()))

    def test_addresses(self):
        for a in ("127.0.0.1", "10.1.2.3", "172.16.0.9", "172.31.255.1", "192.168.0.7"):
            self.assertEqual(settings.address(a), a)
        for a in ("0.0.0.0", "8.8.8.8", "172.32.0.1", "169.254.1.1", "::1", "localhost", "192.168.1", "192.168.001.1", "", None, "224.0.0.1"):
            with self.assertRaises(settings.SettingsError, msg=repr(a)):
                settings.address(a)
        for bad in ({"Port": 80}, {"Port": 70000}, {"Tokenenv": "a b"}, {"Address": "0.0.0.0"}):
            with self.assertRaises(settings.SettingsError, msg=repr(bad)):
                settings.Settings(bad)

    def test_a_broken_token_never_means_anonymous(self):
        v = settings.Settings({"Tokenenv": "T"})
        for env in ({}, {"T": ""}, {"T": "short"}, {"T": "with space 0123456789"}, {"T": "a" * 600}):
            with self.assertRaises(settings.SettingsError):
                v.token(env)
        self.assertEqual(v.token({"T": "k" * 32}), "k" * 32)

    def test_roots(self):
        self.assertEqual(settings.Scope(PROJECT, SANDBOX).tag, "tdl:" + PROJECT)
        for root in ("/", "/project1", "/project1/../x", "/sys/x", "/project1/x/", "project1/x", "/project1/a b"):
            with self.assertRaises(settings.SettingsError, msg=root):
                settings.Scope(PROJECT, root)

    def test_what_cannot_be_written(self):
        for d in ({"mode": "expression", "expr": "absTime.seconds"}, {"mode": "bind", "expr": "me.par.x"}, {"mode": "constant", "value": 1}, {"mode": "default"}):
            form.writable("gain", "Float", d)
        for code, style, d in (
            ("E610", "Pulse", {"mode": "constant", "value": 1}), ("E702", "Float", {"mode": "export", "source": "a", "channel": 0}),
            ("E210", "Float", {"mode": "expression", "expr": "1 +"}), ("E702", "Float", {"mode": "opaque"}),
        ):  # fmt: skip
            with self.assertRaises(apply.Denied) as e:
                form.writable("gain", style, d)
            self.assertEqual(e.exception.code, code)


class Dispatch(unittest.TestCase):
    def setUp(self):
        self.main = threading.get_ident()
        self.d = dispatcher.Dispatcher(2, lambda: threading.get_ident() == self.main)

    def ask(self, work, timeout=5):
        out = []

        def run():
            try:
                out.append(self.d.submit(work, timeout))
            except Exception as e:  # noqa: BLE001
                out.append(e)

        t = threading.Thread(target=run)
        t.start()
        return t, out

    def wait(self, n):
        end = time.monotonic() + 5
        while self.d.health()["waiting"] < n and time.monotonic() < end:
            time.sleep(0.001)
        self.assertEqual(self.d.health()["waiting"], n)

    def test_work_runs_in_order_on_the_main_thread(self):
        seen = []
        a = self.ask(lambda: seen.append(("a", threading.get_ident())) or 1)
        self.wait(1)
        b = self.ask(lambda: seen.append(("b", threading.get_ident())) or 1 / 0)
        self.wait(2)
        self.d.pump(1)
        a[0].join(5), b[0].join(5)
        self.assertEqual(seen, [("a", self.main), ("b", self.main)])
        self.assertEqual(a[1], [1])
        self.assertIsInstance(b[1][0], ZeroDivisionError)

    def test_an_expired_job_never_runs(self):
        ran = []
        t, out = self.ask(lambda: ran.append(1), 0.05)
        t.join(5)
        self.assertIsInstance(out[0], dispatcher.Expired)
        self.assertFalse(out[0].started)
        self.d.pump(1)
        self.assertEqual(ran, [])

    def test_a_started_job_reports_that_it_started(self):
        t, out = self.ask(lambda: time.sleep(0.3), 0.1)
        self.wait(1)
        self.d.pump(1)
        t.join(5)
        self.assertTrue(out[0].started)

    def test_the_queue_is_bounded_and_not_reentrant(self):
        a = self.ask(lambda: self.d.pump())
        self.wait(1)
        b = self.ask(lambda: 2)
        self.wait(2)
        c = self.ask(lambda: 3)
        c[0].join(5)
        self.assertIsInstance(c[1][0], dispatcher.Busy)
        self.d.pump(1)
        a[0].join(5), b[0].join(5)
        self.assertEqual((a[1], b[1]), ([0], [2]))

    def test_only_the_main_thread_pumps_and_close_cancels(self):
        errors = []

        def other():
            try:
                self.d.pump()
            except RuntimeError as e:
                errors.append(e)

        t = threading.Thread(target=other)
        t.start(), t.join()
        self.assertEqual(len(errors), 1)
        w, out = self.ask(lambda: 1)
        self.wait(1)
        self.d.close()
        w.join(5)
        self.assertFalse(out[0].started)
        self.assertRaises(dispatcher.Busy, self.d.submit, lambda: 1, 1)


class Records(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.path = os.path.join(d.name, "sub", "journal.sqlite")

    def test_an_interrupted_write_becomes_unknown_not_repeatable(self):
        j = journal.Journal(self.path)
        self.assertEqual(j.begin("s", "r", "h", "p", "/x/y", 2), (True, None))
        j.step("s", "r", 0, "done", {"name": "a"})
        # The process ends here without `finish`.
        j.close()
        j = journal.Journal(self.path)
        self.addCleanup(j.close)
        fresh, row = j.begin("s", "r", "h", "p", "/x/y", 2)
        self.assertEqual((fresh, row["state"]), (False, "unknown"))
        state, more = j.status("s2", "s", "r", "h")
        self.assertEqual((state, more["steps"][0]["index"]), ("unavailable", 0))

    def test_not_applied_is_a_promise(self):
        j = journal.Journal(self.path)
        self.addCleanup(j.close)
        self.assertEqual(j.status("s", "s", "r", "h")[0], "not_applied")
        fresh, row = j.begin("s", "r", "h", "p", "/x/y", 1)
        self.assertEqual((fresh, row["state"]), (False, "canceled"))
        self.assertEqual(j.status("s", "old", "r", "h")[0], "unavailable")
        self.assertEqual(j.status("s", "s", "r", "other")[0], "other_plan")

    def test_a_newer_file_is_left_alone(self):
        journal.Journal(self.path).close()
        db = sqlite3.connect(self.path)
        db.execute("PRAGMA user_version=99")
        db.close()
        self.assertRaises(journal.JournalError, journal.Journal, self.path)


class Http(Rig):
    """Bytes on the wire. Nothing refused here may reach the main thread."""

    def prepare(self):
        self.install(limits={"body_bytes": 4096, "connections": 3, "read_ms": 400, "request_ms": 300})
        self.host = "%s:%d" % (ADDRESS, self.port)
        self.before = self.runtime.dispatcher.health()["executed"]

    def raw(self, data, wait=5):
        with socket.create_connection((ADDRESS, self.port), wait) as s:
            s.settimeout(wait)
            try:
                s.sendall(data)
            except OSError:
                pass
            out = b""
            try:
                while True:
                    x = s.recv(65536)
                    if not x:
                        break
                    out += x
            except OSError:
                pass
        return out

    def message(self, body, method="POST", path="/mcp", drop=(), version="HTTP/1.1", more=()):
        h = {"Host": self.host, "Content-Type": "application/json", "Content-Length": str(len(body))}
        lines = ["%s %s %s" % (method, path, version)] + ["%s: %s" % (k, v) for k, v in h.items() if k not in drop] + list(more)
        return ("\r\n".join(lines) + "\r\n\r\n").encode("latin-1") + body

    def status(self, data):
        out = self.raw(data)
        self.assertTrue(out.startswith(b"HTTP/1.1 "), out[:80])
        return int(out[9:12])

    def call(self, name="tdl_hello", arguments=None):
        a = {"protocol": "tdl.host/2"} if arguments is None else arguments
        return json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": a}}).encode()

    def test_requests_that_are_refused_before_any_work(self):
        b = self.call()
        cases = [
            (421, self.message(b, drop=["Host"], more=["Host: evil.example:80"])), (421, self.message(b, drop=["Host"])),
            (400, self.message(b, more=["Host: " + self.host])), (403, self.message(b, more=["Origin: http://evil.example"])),
            (403, self.message(b, more=["Origin: null"])), (400, self.message(b, more=["Authorization: Bearer abc"])),
            (405, self.message(b"", method="GET")), (405, self.message(b"", method="OPTIONS")), (404, self.message(b, path="/")),
            (404, self.message(b, path="/mcp?x=1")), (415, self.message(b, drop=["Content-Type"], more=["Content-Type: text/plain"])),
            (411, self.message(b, drop=["Content-Length"])), (411, self.message(b, drop=["Content-Length"], more=["Content-Length: -5"])),
            (400, self.message(b, more=["Content-Length: 3"])), (400, self.message(b, more=["Transfer-Encoding: chunked"])),
            (413, self.message(b, drop=["Content-Length"], more=["Content-Length: 5000"])), (400, self.message(b, more=["Expect: 100-continue"])),
            (505, self.message(b, version="HTTP/1.0")), (400, self.message(b, more=["MCP-Protocol-Version: 1999-01-01"])),
            (400, self.message(b'{"a":1,"a":2}')), (400, self.message(b"[NaN]")), (400, self.message(b"\xff\xfe")), (400, self.message(b"")),
        ]  # fmt: skip
        for want, data in cases:
            self.assertEqual(self.status(data), want, data[:300])
        self.assertEqual(self.runtime.dispatcher.health()["executed"], self.before)
        self.assertEqual(self.runtime.dispatcher.health()["waiting"], 0)

    def test_protocol_errors_do_no_work(self):
        def reply(v):
            out = self.raw(self.message(json.dumps(v).encode()))
            return json.loads(out.split(b"\r\n\r\n", 1)[1])

        base = {"jsonrpc": "2.0", "id": 1}
        self.assertEqual(reply([base])["error"]["code"], -32600)
        self.assertEqual(reply(dict(base, method="nope"))["error"]["code"], -32601)
        self.assertEqual(reply(dict(base, id=True, method="ping"))["error"]["code"], -32600)
        for name in ("tdl_exec", "eval", None):
            self.assertEqual(reply(dict(base, method="tools/call", params={"name": name, "arguments": {}}))["error"]["code"], -32602)
        for a in ({}, {"protocol": 1}, {"protocol": "tdl.host/2", "x": 1}, []):
            self.assertTrue(reply(dict(base, method="tools/call", params={"name": "tdl_hello", "arguments": a}))["result"]["isError"])
        names = {t["name"] for t in reply(dict(base, method="tools/list"))["result"]["tools"]}
        self.assertEqual(names, {"tdl_hello", "tdl_snapshot", "tdl_apply", "tdl_pulse", "tdl_status", "tdl_observe", "tdl_trial", "tdl_end_trial", "tdl_layout", "tdl_networks", "tdl_move", "tdl_classes", "tdl_ownership", "tdl_asset", "tdl_component"})
        self.assertEqual(self.runtime.dispatcher.health()["executed"], self.before)

    def test_slow_and_excess_connections_do_not_block_the_host(self):
        idle = [socket.create_connection((ADDRESS, self.port), 5) for _ in range(3)]
        self.addCleanup(lambda: [s.close() for s in idle])
        time.sleep(0.05)
        t = time.monotonic()
        self.assertEqual(self.raw(self.message(self.call()), 2), b"")
        self.assertLess(time.monotonic() - t, 1)
        # The idle connections are dropped after the read limit and the host answers again.
        time.sleep(0.6)
        self.assertEqual(self.status(self.message(b'{"jsonrpc":"2.0","id":1,"method":"ping"}')), 200)
        half = self.message(self.call())[:-10]
        t = time.monotonic()
        self.raw(half)
        self.assertLess(time.monotonic() - t, 2)
        self.assertEqual(self.runtime.dispatcher.health()["executed"], self.before)

    def test_a_client_that_left_does_not_leave_work_behind(self):
        with socket.create_connection((ADDRESS, self.port), 5) as s:
            s.sendall(self.message(self.call()))
        time.sleep(0.5)
        td.frame()
        h = self.runtime.dispatcher.health()
        self.assertEqual((h["executed"], h["waiting"], h["expired"]), (self.before, 0, 1))


class Redirect(Rig):
    def prepare(self):
        pass

    def test_the_client_follows_no_redirect(self):
        hits = []
        s = socket.create_server((ADDRESS, self.port))
        self.addCleanup(s.close)

        def serve():
            while True:
                try:
                    c, _ = s.accept()
                except OSError:
                    return
                with c:
                    hits.append(c.recv(65536))
                    c.sendall(b"HTTP/1.1 307 Temporary Redirect\r\nLocation: %s\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" % self.url.encode())

        threading.Thread(target=serve, daemon=True).start()
        code, v = self.tdl("snapshot", "--out", os.path.join(self.tmp, "s.json"))
        self.assertNotEqual(code, 0)
        self.assertIn("307", json.dumps(v))
        self.assertEqual(len(hits), 1)


class Golden(Rig):
    def test_the_request_of_the_real_client_matches_the_recorded_one(self):
        """Recorded from `tdl`. A difference means that the wire contract changed: bump the protocol or fix the client."""
        seen, run = [], self.runtime.applier.run
        self.runtime.applier.run = lambda a: seen.append(json.loads(json.dumps(a))) or run(a)
        self.sync()
        r, path = seen[0], os.path.join(FIXTURES, "apply_create.json")
        for k in ("request_id", "session", "base_revision", "plan_hash", "target"):
            r[k] = "<%s>" % k
        for k in ("session", "base_revision", "target", "intent"):
            r["plan"][k] = "<%s>" % k
        r["plan"]["root_object"]["handle"] = "<handle>"
        if os.environ.get("TDL_RECORD"):
            with open(path, "w", encoding="utf-8") as f:
                json.dump(r, f, indent=2, sort_keys=True)
        with open(path, encoding="utf-8") as f:
            self.assertEqual(r, json.load(f))


class Installer(Rig):
    def prepare(self):
        pass

    def refused(self, text, **k):
        before = [o.path for o in td.everything()]
        with self.assertRaisesRegex(manage.SetupError, text):
            self.install(**k)
        self.assertEqual([o.path for o in td.everything()], before)

    def test_nothing_foreign_is_touched(self):
        self.refused("Port must be", port=80)
        self.refused("private LAN address", address="8.8.8.8")
        td.op("/").create("baseCOMP", "tdl_bridge")
        self.refused("not a tdl bridge")

    def test_an_occupied_component_stays_yours(self):
        mine = self.sandbox().create("noiseTOP", "mine")
        self.install()
        self.assertEqual(self.op("mine").id, mine.id)
        self.assertFalse(mine.tags)
        self.fails(3, "E731", "plan", "--out", self.change)

    def test_the_settings_are_parameters_of_the_component(self):
        self.install()
        comp = td.op("/tdl_bridge")
        self.assertEqual([p.name for p in comp.customPars], ["Active", "Address", "Port", "Tokenenv"])
        old, new = self.url, free_port()
        comp.par.Port.val = new
        watch = comp.op("watch")
        self.assertEqual((watch.par.op.val, watch.par.pars.val, watch.par.active.val), ("..", "Active Address Port Tokenenv", True))
        quiet(watch.module.onValueChange, comp.par.Port, self.port)
        self.fails(2, "cannot connect", "doctor")
        self.edit_file("tdl.toml", old, old.replace(str(self.port), str(new)))
        self.ok("doctor")
        comp.par.Active.val = False
        quiet(watch.module.onValueChange, comp.par.Active, True)
        self.assertIsNone(getattr(sys, "_tdl_bridge_runtime", None))
        # An upgrade keeps what a person set.
        quiet(install.install)
        self.assertEqual(comp.par.Port.val, new)
        self.ok("doctor")

    def test_a_component_with_fewer_parameters_uses_the_defaults(self):
        self.install()
        comp = td.op("/tdl_bridge")
        del comp._pars["Tokenenv"]
        quiet(install.restart)
        self.ok("doctor")

    def test_repeating_upgrading_disabling_and_removing(self):
        first = self.install()
        self.sync()
        ids = {o.name: o.id for o in self.op().children}
        again = self.install()
        self.assertEqual(first["session"], again["session"])
        self.assertEqual(sum(o.name.startswith("tdl_bridge") for o in td.op("/").children), 1)
        quiet(install.disable)
        self.assertNotEqual(self.tdl("plan", "--out", self.change)[0], 0)
        self.assertIsNone(quiet(install.inspect)["running"])
        quiet(install.restart)
        self.settled()
        quiet(install.uninstall)
        self.assertIsNone(td.op("/tdl_bridge"))
        self.assertEqual({o.name: o.id for o in self.op().children}, ids)

    def stale_upgrade(self):
        """An installer that TouchDesigner loaded before the upgrade puts in the new files, but only those that it knows."""
        known = ("canon", "settings", "dispatcher", "journal", "introspect", "snapshot", "apply", "protocol", "server", "runtime", "manage")
        with mock.patch.object(install, "MODULES", known), self.assertRaisesRegex(ImportError, "restart TouchDesigner, then run install.install"):
            quiet(install.install)
        self.assertIsNone(self.runtime)

    def test_a_bridge_broken_by_a_stale_installer_is_repaired(self):
        first = self.install(limits={"queue": 7})
        self.sync()
        ids = {o.name: o.id for o in self.op().children}
        comp = td.op("/tdl_bridge")
        settings_before, mark = {p.name: p.val for p in comp.customPars}, manage.mark(comp)
        self.stale_upgrade()
        again = quiet(install.install)
        self.assertEqual(again["session"], first["session"])
        self.assertEqual(td.op("/tdl_bridge").id, comp.id)
        self.assertEqual({p.name: p.val for p in comp.customPars}, settings_before)
        self.assertEqual(manage.mark(comp), mark)
        self.assertEqual(again["recent_requests"], self.runtime.journal.recent(5))
        self.assertEqual(len(again["recent_requests"]), 1)
        self.assertEqual({o.name: o.id for o in self.op().children}, ids)
        self.settled()

    def test_a_bridge_broken_by_a_stale_installer_can_be_disabled_and_removed(self):
        self.install()
        self.stale_upgrade()
        comp = td.op("/tdl_bridge")
        quiet(install.disable)
        self.assertFalse(comp.par.Active.val)
        quiet(install.uninstall)
        self.assertIsNone(td.op("/tdl_bridge"))

    def test_a_project_opened_in_a_running_touchdesigner(self):
        """Neither onExit nor onStart is promised there. The old listener must give up the port."""
        self.install()
        self.sync()
        old = self.runtime
        td.reopen(onstart=False)
        td.frame()
        self.assertIsNot(self.runtime, old)
        self.assertFalse(old.listener.alive())
        self.ok("sync", "adopt", "--confirm-session", self.runtime.host.session)
        self.settled()

    def test_a_bridge_that_cannot_start_is_reported_once_and_not_every_frame(self):
        self.install()
        td.op("/tdl_bridge").par.Address.val = "8.8.8.8"
        td.reopen(onstart=False)
        self.runtime.close()
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            for _ in range(5):
                td.frame()
        self.assertEqual(out.getvalue().count("did not start"), 1)

    def test_a_paused_timeline_does_not_stop_the_bridge(self):
        self.install()
        td.paused = True
        self.sync()
        self.settled()

    def test_ports_and_addresses_that_cannot_be_used(self):
        s = socket.create_server((ADDRESS, self.port))
        self.addCleanup(s.close)
        with self.assertRaisesRegex(RuntimeError, "in use"):
            self.install()
        with self.assertRaisesRegex(RuntimeError, "no such address"):
            self.install(address="10.255.255.254", port=free_port())

    def test_the_tox_holds_the_parameters_and_nothing_of_this_machine(self):
        self.install()
        path = os.path.join(self.tmp, "tdl_bridge.tox")
        quiet(install.export_tox, path)
        with open(path, "rb") as f:
            data = f.read()
        self.assertNotIn(self.tmp.encode(), data)
        self.assertEqual(json.loads(data)["parameters"]["Port"], self.port)
        self.assertRaises(manage.SetupError, quiet, install.export_tox, path)
        self.assertEqual(td.op("/tdl_bridge").storage[manage.MARK]["state"], self.state)
        self.sync()
        self.settled()


if __name__ == "__main__":
    unittest.main()
