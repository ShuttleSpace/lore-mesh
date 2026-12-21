#!/usr/bin/env python3
"""Isolated control-state SQLite fault/lock/recovery harness (P-1-07).

This never opens or edits a Lore store. It exercises the future Lo control-state
database contract on disposable SQLite fixtures: WAL-like transactional state,
explicit OUTCOME_UNKNOWN recovery by remote reread, corruption quarantine/restore,
and SQLITE_BUSY lock handling.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import sqlite3
import tempfile
import time
from pathlib import Path

RESULT = {
    "harness": "sqlite_control_state_fault_harness",
    "scope": "isolated disposable control-state fixture; no Lore store access",
    "scenarios": {},
    "assertions": {},
    "performance_baseline": {},
}


def log(msg: str) -> None:
    print(msg, flush=True)


def connect(path: Path, timeout: float = 0.2) -> sqlite3.Connection:
    conn = sqlite3.connect(path, timeout=timeout, isolation_level=None)
    conn.execute("PRAGMA journal_mode=DELETE")
    conn.execute("PRAGMA synchronous=FULL")
    conn.execute("PRAGMA foreign_keys=ON")
    return conn


def init_control(path: Path) -> sqlite3.Connection:
    conn = connect(path)
    conn.executescript(
        """
        CREATE TABLE operations (
          operation_id TEXT PRIMARY KEY,
          request_hash TEXT NOT NULL,
          state TEXT NOT NULL,
          payload_hash TEXT NOT NULL,
          revision INTEGER,
          error TEXT
        );
        CREATE TABLE refs (
          name TEXT PRIMARY KEY,
          revision INTEGER NOT NULL,
          content_hash TEXT NOT NULL
        );
        CREATE TABLE fragments (
          hash TEXT PRIMARY KEY,
          size INTEGER NOT NULL
        );
        INSERT INTO refs(name, revision, content_hash) VALUES('main', 1, 'base');
        """
    )
    return conn


def init_remote(path: Path) -> sqlite3.Connection:
    conn = connect(path)
    conn.executescript(
        """
        CREATE TABLE refs (
          name TEXT PRIMARY KEY,
          revision INTEGER NOT NULL,
          content_hash TEXT NOT NULL
        );
        CREATE TABLE objects (hash TEXT PRIMARY KEY, payload TEXT NOT NULL);
        INSERT INTO refs(name, revision, content_hash) VALUES('main', 1, 'base');
        """
    )
    return conn


def backup_db(src: Path, dst: Path) -> None:
    for suffix in ("-wal", "-shm", "-journal"):
        p = Path(str(src) + suffix)
        if p.exists():
            p.unlink()
    shutil.copy2(src, dst)


def restore_db(src: Path, dst: Path) -> None:
    for suffix in ("-wal", "-shm", "-journal"):
        p = Path(str(dst) + suffix)
        if p.exists():
            p.unlink()
    shutil.copy2(src, dst)


def corrupt_db(path: Path) -> str:
    data = bytearray(path.read_bytes())
    if len(data) < 4096:
        data.extend(b"\x00" * (4096 - len(data)))
    data[:256] = b"CORRUPTED-NOT-A-SQLITE-DATABASE" * 8
    data[256:512] = os.urandom(256)
    path.write_bytes(data)
    return f"wrote 512 corrupt bytes at offset 0 ({len(data)} bytes total)"


def check_db(path: Path) -> tuple[bool, str]:
    try:
        conn = connect(path, timeout=0.2)
        row = conn.execute("PRAGMA integrity_check").fetchone()
        conn.close()
        if row and row[0] == "ok":
            return True, "integrity_check=ok"
        return False, f"integrity_check={row[0] if row else 'empty'}"
    except sqlite3.DatabaseError as exc:
        return False, f"DatabaseError: {exc}"


def request_hash(operation_id: str, payload_hash: str) -> str:
    return hashlib.sha256(f"{operation_id}:{payload_hash}".encode()).hexdigest()


def intent(conn: sqlite3.Connection, op_id: str, payload_hash: str) -> None:
    req = request_hash(op_id, payload_hash)
    conn.execute("BEGIN IMMEDIATE")
    try:
        row = conn.execute(
            "SELECT request_hash, state FROM operations WHERE operation_id=?", (op_id,)
        ).fetchone()
        if row:
            if row[0] != req:
                raise RuntimeError("idempotency conflict: same operation_id different request_hash")
            if row[1] in ("VERIFIED", "PUBLISHED"):
                conn.execute("COMMIT")
                return
            raise RuntimeError(f"operation already exists in state {row[1]}")
        conn.execute(
            "INSERT INTO operations(operation_id, request_hash, state, payload_hash) VALUES(?,?,?,?)",
            (op_id, req, "INTENT", payload_hash),
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise


def verify(conn: sqlite3.Connection, op_id: str, payload: bytes) -> None:
    digest = hashlib.sha256(payload).hexdigest()
    conn.execute("BEGIN IMMEDIATE")
    try:
        row = conn.execute(
            "SELECT state, payload_hash, request_hash FROM operations WHERE operation_id=?", (op_id,)
        ).fetchone()
        if not row or row[0] not in ("INTENT", "VERIFIED"):
            raise RuntimeError("verify requires INTENT or VERIFIED operation")
        if row[1] != digest:
            raise RuntimeError("payload hash mismatch")
        if row[0] == "INTENT":
            conn.execute(
                "UPDATE operations SET state='VERIFIED' WHERE operation_id=?", (op_id,)
            )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise


def remote_read(remote: sqlite3.Connection) -> tuple[int, str]:
    row = remote.execute("SELECT revision, content_hash FROM refs WHERE name='main'").fetchone()
    return int(row[0]), str(row[1])


def remote_cas_publish(remote: sqlite3.Connection, expected_rev: int, new_rev: int, payload_hash: str) -> None:
    remote.execute("BEGIN IMMEDIATE")
    try:
        cur = remote.execute(
            "UPDATE refs SET revision=?, content_hash=? WHERE name='main' AND revision=?",
            (new_rev, payload_hash, expected_rev),
        )
        if cur.rowcount != 1:
            raise RuntimeError("CAS conflict")
        remote.execute(
            "INSERT OR REPLACE INTO objects(hash, payload) VALUES(?,?)",
            (payload_hash, payload_hash),
        )
        remote.execute("COMMIT")
    except Exception:
        remote.execute("ROLLBACK")
        raise


def mark_published(conn: sqlite3.Connection, op_id: str, revision: int) -> None:
    conn.execute("BEGIN IMMEDIATE")
    try:
        conn.execute(
            "UPDATE operations SET state='PUBLISHED', revision=? WHERE operation_id=?",
            (revision, op_id),
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise


def mark_unknown(conn: sqlite3.Connection, op_id: str, reason: str) -> None:
    conn.execute("BEGIN IMMEDIATE")
    try:
        conn.execute(
            "UPDATE operations SET state='OUTCOME_UNKNOWN', error=? WHERE operation_id=?",
            (reason, op_id),
        )
        conn.execute("COMMIT")
    except Exception:
        conn.execute("ROLLBACK")
        raise


def reconcile(conn: sqlite3.Connection, remote: sqlite3.Connection, op_id: str) -> str:
    row = conn.execute(
        "SELECT payload_hash, state, revision FROM operations WHERE operation_id=?", (op_id,)
    ).fetchone()
    if not row:
        return "not_found"
    payload_hash, state, revision = row
    rev, hash_at_ref = remote_read(remote)
    if state == "OUTCOME_UNKNOWN":
        if hash_at_ref == payload_hash and rev > 1:
            mark_published(conn, op_id, rev)
            return "resolved_published"
        return "resolved_not_published"
    return state


def scenario_corruption_before_publish(work: Path) -> dict:
    d = work / "corrupt_before_publish"
    d.mkdir()
    control = init_control(d / "control.db")
    remote = init_remote(d / "remote.db")
    payload = b"payload-before-publish"
    ph = hashlib.sha256(payload).hexdigest()
    op = "op-before-publish"
    intent(control, op, ph)
    verify(control, op, payload)
    control.close()
    backup_db(d / "control.db", d / "backup.db")
    detail = corrupt_db(d / "control.db")
    ok, check = check_db(d / "control.db")
    assert not ok, "corruption must be detected"
    assert remote_read(remote) == (1, "base")
    restore_db(d / "backup.db", d / "control.db")
    control = connect(d / "control.db")
    assert check_db(d / "control.db")[0]
    mark_unknown(control, op, "sqlite_corruption before publish")
    rec = reconcile(control, remote, op)
    assert rec == "resolved_not_published", rec
    rev, _ = remote_read(remote)
    remote_cas_publish(remote, rev, rev + 1, ph)
    mark_published(control, op, rev + 1)
    assert remote_read(remote) == (2, ph)
    control.close()
    remote.close()
    return {
        "fault": "corrupt control.db after INTENT+VERIFY before CAS publish",
        "corruption_detail": detail,
        "integrity_after_corruption": check,
        "remote_unchanged_before_retry": True,
        "restore_backup": "PASS",
        "reconcile": rec,
        "retry_publish": "PASS revision=2",
        "status": "PASS",
    }


def scenario_corruption_after_remote_cas(work: Path) -> dict:
    d = work / "corrupt_after_remote_cas"
    d.mkdir()
    control = init_control(d / "control.db")
    remote = init_remote(d / "remote.db")
    payload = b"payload-after-remote-cas"
    ph = hashlib.sha256(payload).hexdigest()
    op = "op-after-remote-cas"
    intent(control, op, ph)
    verify(control, op, payload)
    control.close()
    backup_db(d / "control.db", d / "backup.db")
    remote_cas_publish(remote, 1, 2, ph)  # remote committed, local state record not yet written
    detail = corrupt_db(d / "control.db")
    ok, check = check_db(d / "control.db")
    assert not ok, "corruption must be detected"
    restore_db(d / "backup.db", d / "control.db")
    control = connect(d / "control.db")
    mark_unknown(control, op, "sqlite_corruption after remote CAS before local record")
    rec = reconcile(control, remote, op)
    assert rec == "resolved_published", rec
    assert remote_read(remote) == (2, ph)
    # retry must not publish revision 3: operation is now resolved PUBLISHED
    row = control.execute("SELECT state, revision FROM operations WHERE operation_id=?", (op,)).fetchone()
    assert row == ("PUBLISHED", 2), row
    control.close()
    remote.close()
    return {
        "fault": "corrupt control.db after remote CAS publish before local PUBLISHED record",
        "corruption_detail": detail,
        "integrity_after_corruption": check,
        "restore_backup": "PASS",
        "remote_reread": "main revision=2 hash matches payload",
        "reconcile": rec,
        "no_duplicate_publish": "PASS revision stays 2",
        "status": "PASS",
    }


def scenario_corruption_during_verify(work: Path) -> dict:
    d = work / "corrupt_during_verify"
    d.mkdir()
    control = init_control(d / "control.db")
    remote = init_remote(d / "remote.db")
    payload = b"payload-during-verify"
    ph = hashlib.sha256(payload).hexdigest()
    op = "op-during-verify"
    intent(control, op, ph)
    control.close()
    backup_db(d / "control.db", d / "backup.db")
    detail = corrupt_db(d / "control.db")
    verify_failed = False
    conn = None
    try:
        conn = connect(d / "control.db")
        verify(conn, op, payload)
    except sqlite3.DatabaseError:
        verify_failed = True
    finally:
        if conn is not None:
            conn.close()
    assert verify_failed, "verify must fail on corrupt control DB"
    assert remote_read(remote) == (1, "base")
    restore_db(d / "backup.db", d / "control.db")
    control = connect(d / "control.db")
    verify(control, op, payload)
    rev, _ = remote_read(remote)
    remote_cas_publish(remote, rev, rev + 1, ph)
    mark_published(control, op, rev + 1)
    assert remote_read(remote) == (2, ph)
    control.close()
    remote.close()
    return {
        "fault": "corrupt control.db during VERIFY",
        "corruption_detail": detail,
        "verify_detected_error": "PASS",
        "remote_unchanged": "PASS revision=1",
        "restore_backup_and_retry": "PASS revision=2",
        "status": "PASS",
    }


def scenario_lock_conflict(work: Path) -> dict:
    d = work / "lock_conflict"
    d.mkdir()
    control = init_control(d / "control.db")
    payload = b"payload-lock-conflict"
    ph = hashlib.sha256(payload).hexdigest()
    op = "op-lock-conflict"
    writer = connect(d / "control.db", timeout=0.05)
    locker = connect(d / "control.db")
    locker.execute("BEGIN EXCLUSIVE")
    locked = False
    try:
        intent(writer, op, ph)
    except sqlite3.OperationalError as exc:
        locked = "locked" in str(exc).lower()
    assert locked, "writer must receive SQLITE_BUSY/locked"
    writer.close()
    locker.execute("ROLLBACK")
    locker.close()
    retry = connect(d / "control.db", timeout=0.2)
    row = retry.execute("SELECT count(*) FROM operations").fetchone()[0]
    assert row == 0, "no partial operation row on lock conflict"
    intent(retry, op, ph)
    verify(retry, op, payload)
    row = retry.execute("SELECT state FROM operations WHERE operation_id=?", (op,)).fetchone()
    assert row == ("VERIFIED",), row
    retry.close()
    control.close()
    return {
        "fault": "external BEGIN EXCLUSIVE lock held on control.db during intent",
        "writer_error": "SQLITE_BUSY/locked",
        "partial_state": "none (0 operation rows)",
        "retry_after_lock_release": "PASS VERIFIED",
        "status": "PASS",
    }


def performance_baseline(work: Path) -> dict:
    d = work / "perf"
    d.mkdir()
    control = init_control(d / "control.db")
    samples = []
    for i in range(25):
        payload = f"payload-{i}".encode()
        ph = hashlib.sha256(payload).hexdigest()
        op = f"op-perf-{i}"
        t0 = time.perf_counter()
        intent(control, op, ph)
        verify(control, op, payload)
        mark_published(control, op, 2 + i)
        samples.append((time.perf_counter() - t0) * 1000.0)
    control.close()
    samples.sort()
    return {
        "operations": 25,
        "operations_per_sample": "intent+verify+publish_record (local SQLite sync=FULL)",
        "p50_ms": round(samples[len(samples) // 2], 3),
        "p95_ms": round(samples[int(len(samples) * 0.95)], 3),
        "max_ms": round(samples[-1], 3),
        "note": "Phase -1 local fixture baseline only; P4-02 performance/resource gates remain DEFERRED.",
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--workdir", default=None)
    parser.add_argument("--json-out", default=None)
    args = parser.parse_args()
    work = Path(args.workdir) if args.workdir else Path(tempfile.mkdtemp(prefix="lo-sqlite-fault-"))
    work.mkdir(parents=True, exist_ok=True)
    log(f"sqlite_control_state_fault_harness WORKDIR={work}")
    try:
        RESULT["scenarios"]["corruption_before_publish"] = scenario_corruption_before_publish(work)
        RESULT["scenarios"]["corruption_after_remote_cas"] = scenario_corruption_after_remote_cas(work)
        RESULT["scenarios"]["corruption_during_verify"] = scenario_corruption_during_verify(work)
        RESULT["scenarios"]["lock_conflict"] = scenario_lock_conflict(work)
        RESULT["performance_baseline"] = performance_baseline(work)
        for k, v in RESULT["scenarios"].items():
            RESULT["assertions"][k] = v["status"]
            log(f"SCENARIO {k}: {v['status']} - {v['fault']}")
        log(
            "PERFORMANCE_BASELINE local_control_state "
            f"p50_ms={RESULT['performance_baseline']['p50_ms']} "
            f"p95_ms={RESULT['performance_baseline']['p95_ms']} "
            f"max_ms={RESULT['performance_baseline']['max_ms']}"
        )
        log("RESULT PASS: sqlite corruption/lock/recovery harness PASS (isolated fixture only)")
        if args.json_out:
            Path(args.json_out).write_text(json.dumps(RESULT, indent=2, ensure_ascii=False) + "\n")
        log(f"RESULT_JSON={json.dumps(RESULT, ensure_ascii=False)}")
        return 0
    finally:
        if not args.workdir:
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
