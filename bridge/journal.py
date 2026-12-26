"""Durable record of write requests, outside the TouchDesigner project. One SQLite file per Windows user."""
import json
import os
import sqlite3
import threading
import time

from . import canon

SCHEMA = """
CREATE TABLE IF NOT EXISTS requests(
  session TEXT NOT NULL, request_id TEXT NOT NULL, plan_hash TEXT NOT NULL, project TEXT NOT NULL, root TEXT NOT NULL,
  state TEXT NOT NULL, operations INTEGER NOT NULL, created REAL NOT NULL, changed REAL NOT NULL, receipt TEXT,
  PRIMARY KEY(session, request_id));
CREATE TABLE IF NOT EXISTS steps(
  session TEXT NOT NULL, request_id TEXT NOT NULL, idx INTEGER NOT NULL, state TEXT NOT NULL, evidence TEXT,
  PRIMARY KEY(session, request_id, idx));
"""
VERSION = 1
MAX_CANCELED = 10000


class JournalError(RuntimeError):
    pass


class Journal:
    """States: running, applied, partial, refused, canceled, unknown.

    `running` is committed before the first change. `canceled` is a promise that the request never runs.
    """

    def __init__(self, path):
        self.path, self._lock = path, threading.RLock()
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            self._db = sqlite3.connect(path, timeout=5, isolation_level=None, check_same_thread=False)
            self._db.row_factory = sqlite3.Row
            found = self._db.execute("PRAGMA user_version").fetchone()[0]
            if found not in (0, VERSION):
                raise JournalError("%s has version %s, this bridge writes %s" % (path, found, VERSION))
            self._db.execute("PRAGMA journal_mode=WAL")
            self._db.execute("PRAGMA synchronous=FULL")
            self._db.executescript(SCHEMA)
            self._db.execute("PRAGMA user_version=%d" % VERSION)
            # A request that was running when the process ended has an unknown outcome.
            self._db.execute("UPDATE requests SET state='unknown', changed=? WHERE state='running'", (time.time(),))
        except (OSError, sqlite3.Error) as e:
            raise JournalError("cannot open the request journal %s: %s" % (path, e)) from None

    def close(self):
        with self._lock:
            self._db.close()

    def _row(self, session, request_id):
        return self._db.execute("SELECT * FROM requests WHERE session=? AND request_id=?", (session, request_id)).fetchone()

    def begin(self, session, request_id, plan_hash, project, root, operations):
        """Claims a request. Returns (True, None), or (False, row) when it is already known."""
        with self._lock:
            row = self._row(session, request_id)
            if row is not None:
                return False, dict(row)
            now = time.time()
            self._db.execute(
                "INSERT INTO requests VALUES(?,?,?,?,?,'running',?,?,?,NULL)",
                (session, request_id, plan_hash, project, root, operations, now, now),
            )
            return True, None

    def find(self, session, request_id):
        with self._lock:
            row = self._row(session, request_id)
            return None if row is None else dict(row)

    def anywhere(self, request_id):
        """The row of a request in any session, because a restart must not make an old one new."""
        with self._lock:
            row = self._db.execute("SELECT * FROM requests WHERE request_id=? ORDER BY created LIMIT 1", (request_id,)).fetchone()
            return None if row is None else dict(row)

    def step(self, session, request_id, index, state, evidence=None):
        with self._lock:
            self._db.execute(
                "INSERT INTO steps VALUES(?,?,?,?,?) ON CONFLICT DO UPDATE SET state=excluded.state, evidence=excluded.evidence",
                (session, request_id, index, state, None if evidence is None else canon.dumps(evidence)),
            )

    def finish(self, session, request_id, state, receipt):
        with self._lock:
            self._db.execute(
                "UPDATE requests SET state=?, changed=?, receipt=? WHERE session=? AND request_id=?",
                (state, time.time(), canon.dumps(receipt), session, request_id),
            )

    def status(self, current, session, request_id, plan_hash):
        """Evidence about a request. An unseen request of the current session is canceled for good first."""
        with self._lock:
            row = self._row(session, request_id)
            if row is None:
                if session != current:
                    return "unavailable", {"detail": "no record of this request in an earlier session"}
                n = self._db.execute("SELECT count(*) FROM requests WHERE session=? AND state='canceled'", (session,)).fetchone()[0]
                if n >= MAX_CANCELED:
                    return "unavailable", {"detail": "too many canceled requests"}
                now = time.time()
                self._db.execute(
                    "INSERT INTO requests VALUES(?,?,?,'','','canceled',0,?,?,NULL)", (session, request_id, plan_hash, now, now)
                )
                return "not_applied", {"detail": "never received; it can no longer run"}
            if row["plan_hash"] != plan_hash:
                return "other_plan", {}
            state = row["state"]
            if state in ("applied", "partial"):
                return state, {"receipt": json.loads(row["receipt"])}
            if state == "refused":
                return "not_applied", {"detail": "refused before any change", "receipt": json.loads(row["receipt"])}
            if state == "canceled":
                return "not_applied", {"detail": "never received; it can no longer run"}
            detail = "still running" if state == "running" else "interrupted; the outcome is unknown"
            return "unavailable", {"detail": detail, "steps": self.steps(session, request_id)}

    def steps(self, session, request_id):
        with self._lock:
            rows = self._db.execute(
                "SELECT idx, state, evidence FROM steps WHERE session=? AND request_id=? ORDER BY idx LIMIT 5000", (session, request_id)
            ).fetchall()
        return [{"index": r["idx"], "state": r["state"], "evidence": json.loads(r["evidence"] or "null")} for r in rows]

    def recent(self, n=20):
        with self._lock:
            rows = self._db.execute(
                "SELECT session, request_id, plan_hash, project, root, state, operations, created FROM requests ORDER BY created DESC LIMIT ?", (n,)
            ).fetchall()
        return [dict(r) for r in rows]
