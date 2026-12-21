#!/usr/bin/env python3
"""SQLite task/event/lease store. Events are append-only and deduped by event_id."""
import json
import sqlite3
import time
import uuid
from pathlib import Path

SCHEMA = """
CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  status TEXT NOT NULL,
  payload TEXT NOT NULL,
  owner TEXT,
  lease_owner TEXT,
  lease_expires REAL,
  lease_outcome TEXT,
  revision INTEGER NOT NULL DEFAULT 0,
  updated_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  event_id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL,
  type TEXT NOT NULL,
  payload TEXT NOT NULL,
  created_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS approvals (
  task_id TEXT NOT NULL,
  approver TEXT NOT NULL,
  approved INTEGER NOT NULL,
  note TEXT,
  created_at REAL NOT NULL,
  PRIMARY KEY (task_id, approver)
);
"""


class StoreError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message


class Store:
    def __init__(self, path):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.conn = sqlite3.connect(str(self.path), timeout=30, isolation_level=None)
        self.conn.row_factory = sqlite3.Row
        self.conn.executescript(SCHEMA)

    def close(self):
        self.conn.close()

    def _now(self):
        return time.time()

    def _tx(self):
        return self.conn.execute("BEGIN IMMEDIATE")

    def put_task(self, task_id, title, payload, status="NOT_STARTED"):
        now = self._now()
        self.conn.execute(
            "INSERT INTO tasks(id,title,status,payload,updated_at) VALUES(?,?,?,?,?) "
            "ON CONFLICT(id) DO UPDATE SET title=excluded.title,payload=excluded.payload,updated_at=excluded.updated_at "
            "WHERE tasks.status IN ('NOT_STARTED','READY')",
            (task_id, title, status, json.dumps(payload, sort_keys=True), now),
        )

    def get_task(self, task_id):
        row = self.conn.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone()
        if not row:
            raise StoreError("NOT_FOUND", f"task not found: {task_id}")
        out = dict(row)
        out["payload"] = json.loads(out["payload"])
        return out

    def list_tasks(self):
        return [dict(r) | {"payload": json.loads(r["payload"])} for r in self.conn.execute("SELECT * FROM tasks ORDER BY id")]

    def append_event(self, event_id, task_id, type_, payload):
        event_id = event_id or str(uuid.uuid4())
        now = self._now()
        try:
            self.conn.execute(
                "INSERT INTO events(event_id,task_id,type,payload,created_at) VALUES(?,?,?,?,?)",
                (event_id, task_id, type_, json.dumps(payload, sort_keys=True), now),
            )
            return {"event_id": event_id, "duplicate": False}
        except sqlite3.IntegrityError:
            return {"event_id": event_id, "duplicate": True}

    def list_events(self, task_id=None, after=None):
        sql = "SELECT * FROM events"
        args = []
        clauses = []
        if task_id:
            clauses.append("task_id=?")
            args.append(task_id)
        if after:
            clauses.append("created_at>?")
            args.append(after)
        if clauses:
            sql += " WHERE " + " AND ".join(clauses)
        sql += " ORDER BY created_at ASC, rowid ASC"
        return [dict(r) | {"payload": json.loads(r["payload"])} for r in self.conn.execute(sql, args)]

    def claim(self, task_id, owner, ttl_seconds=300):
        if not owner:
            raise StoreError("INVALID_PARAMS", "owner required")
        now = self._now()
        self._tx()
        try:
            row = self.conn.execute("SELECT * FROM tasks WHERE id=?", (task_id,)).fetchone()
            if not row:
                raise StoreError("NOT_FOUND", f"task not found: {task_id}")
            if row["status"] in ("PASSED", "NEEDS_USER_INPUT", "CANCELLED"):
                raise StoreError("TERMINAL", f"task {task_id} is {row['status']}")
            if row["lease_owner"] and row["lease_expires"] and row["lease_expires"] > now:
                if row["lease_owner"] != owner:
                    raise StoreError("LEASE_HELD", f"task {task_id} leased by {row['lease_owner']}")
            if row["lease_owner"] and row["lease_expires"] and row["lease_expires"] <= now and not row["lease_outcome"]:
                raise StoreError("STALE_LEASE_UNRESOLVED", "expired lease must be resolved with observed outcome first")
            self.conn.execute(
                "UPDATE tasks SET status='RUNNING', lease_owner=?, lease_expires=?, lease_outcome=NULL, "
                "revision=revision+1, updated_at=? WHERE id=?",
                (owner, now + float(ttl_seconds), now, task_id),
            )
            self.conn.execute("COMMIT")
        except Exception:
            self.conn.execute("ROLLBACK")
            raise
        self.append_event(None, task_id, "task.claimed", {"owner": owner, "ttl_seconds": ttl_seconds})
        return self.get_task(task_id)

    def renew(self, task_id, owner, ttl_seconds=300):
        now = self._now()
        row = self.get_task(task_id)
        if row["lease_owner"] != owner:
            raise StoreError("LEASE_NOT_OWNED", "lease not owned by caller")
        if row["lease_expires"] and row["lease_expires"] <= now:
            raise StoreError("LEASE_EXPIRED", "lease expired")
        self.conn.execute(
            "UPDATE tasks SET lease_expires=?, revision=revision+1, updated_at=? WHERE id=?",
            (now + float(ttl_seconds), now, task_id),
        )
        self.append_event(None, task_id, "task.lease_renewed", {"owner": owner, "ttl_seconds": ttl_seconds})
        return self.get_task(task_id)

    def release(self, task_id, owner):
        row = self.get_task(task_id)
        if row["lease_owner"] != owner:
            raise StoreError("LEASE_NOT_OWNED", "lease not owned by caller")
        now = self._now()
        self.conn.execute(
            "UPDATE tasks SET lease_owner=NULL, lease_expires=NULL, lease_outcome=NULL, status='READY', "
            "revision=revision+1, updated_at=? WHERE id=?",
            (now, task_id),
        )
        self.append_event(None, task_id, "task.lease_released", {"owner": owner})
        return self.get_task(task_id)

    def resolve_stale_lease(self, task_id, actor, observed_outcome):
        if not observed_outcome:
            raise StoreError("INVALID_PARAMS", "observed_outcome required")
        now = self._now()
        row = self.get_task(task_id)
        if row["lease_owner"] is None:
            raise StoreError("LEASE_NOT_OWNED", "no stale lease")
        if row["lease_expires"] and row["lease_expires"] > now:
            raise StoreError("LEASE_HELD", "lease has not expired")
        self.conn.execute(
            "UPDATE tasks SET lease_owner=NULL, lease_expires=NULL, lease_outcome=?, status='READY', "
            "revision=revision+1, updated_at=? WHERE id=?",
            (observed_outcome, now, task_id),
        )
        self.append_event(None, task_id, "task.stale_lease_resolved", {"actor": actor, "observed_outcome": observed_outcome})
        return self.get_task(task_id)

    def update_status(self, task_id, status, actor=None):
        allowed = {"NOT_STARTED", "READY", "RUNNING", "REVIEW", "PASSED", "FAILED", "BLOCKED", "NEEDS_USER_INPUT", "DEFERRED", "CANCELLED"}
        if status not in allowed:
            raise StoreError("INVALID_PARAMS", f"invalid status: {status}")
        row = self.get_task(task_id)
        now = self._now()
        if status in ("PASSED", "NEEDS_USER_INPUT", "CANCELLED"):
            self.conn.execute(
                "UPDATE tasks SET status=?, lease_owner=NULL, lease_expires=NULL, lease_outcome=NULL, "
                "revision=revision+1, updated_at=? WHERE id=?",
                (status, now, task_id),
            )
        else:
            self.conn.execute(
                "UPDATE tasks SET status=?, revision=revision+1, updated_at=? WHERE id=?",
                (status, now, task_id),
            )
        self.append_event(None, task_id, "task.status_changed", {"from": row["status"], "to": status, "actor": actor})
        return self.get_task(task_id)

    def approve(self, task_id, approver, approved, note=None):
        if not approver:
            raise StoreError("INVALID_PARAMS", "approver required")
        self.conn.execute(
            "INSERT INTO approvals(task_id,approver,approved,note,created_at) VALUES(?,?,?,?,?) "
            "ON CONFLICT(task_id,approver) DO UPDATE SET approved=excluded.approved,note=excluded.note,created_at=excluded.created_at",
            (task_id, approver, 1 if approved else 0, note, self._now()),
        )
        self.append_event(None, task_id, "task.approval", {"approver": approver, "approved": bool(approved), "note": note})
        return {"task_id": task_id, "approver": approver, "approved": bool(approved)}

    def approvals(self, task_id):
        return [dict(r) for r in self.conn.execute("SELECT * FROM approvals WHERE task_id=? ORDER BY created_at", (task_id,))]
