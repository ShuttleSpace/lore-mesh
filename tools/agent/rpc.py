#!/usr/bin/env python3
"""Line-delimited JSON-RPC 2.0 server over stdio for the work-package store."""
import argparse
import json
import sys

from .store import Store, StoreError


class RpcServer:
    def __init__(self, store, default_actor="rpc-user"):
        self.store = store
        self.actor = default_actor

    def dispatch(self, method, params):
        p = params or {}
        if method == "wp.create":
            wp = p.get("task") or p
            task_id = wp.get("id") or p.get("task_id")
            if not task_id:
                raise StoreError("INVALID_PARAMS", "task id required")
            self.store.put_task(task_id, wp.get("title", task_id), wp, wp.get("status", "NOT_STARTED"))
            return self.store.get_task(task_id)
        if method in ("wp.get", "tasks.get"):
            return self.store.get_task(p["task_id"])
        if method in ("wp.list", "tasks.list"):
            return self.store.list_tasks()
        if method == "wp.claim":
            return self.store.claim(p["task_id"], p.get("owner", self.actor), p.get("ttl_seconds", 300))
        if method == "wp.renewLease":
            return self.store.renew(p["task_id"], p.get("owner", self.actor), p.get("ttl_seconds", 300))
        if method == "wp.releaseLease":
            return self.store.release(p["task_id"], p.get("owner", self.actor))
        if method == "wp.resolveStaleLease":
            return self.store.resolve_stale_lease(p["task_id"], p.get("actor", self.actor), p.get("observed_outcome", ""))
        if method == "wp.updateStatus":
            if "status" not in p:
                raise StoreError("INVALID_PARAMS", "status required")
            return self.store.update_status(p["task_id"], p["status"], p.get("actor", self.actor))
        if method == "wp.approve":
            return self.store.approve(p["task_id"], p.get("approver", self.actor), bool(p.get("approved")), p.get("note"))
        if method == "wp.cancel":
            return self.store.update_status(p["task_id"], "CANCELLED", p.get("actor", self.actor))
        if method == "events.list":
            return self.store.list_events(p.get("task_id"), p.get("after"))
        raise StoreError("METHOD_NOT_FOUND", f"method not found: {method}")

    def handle(self, request):
        req_id = request.get("id")
        method = request.get("method", "")
        is_notification = "id" not in request
        try:
            if not isinstance(method, str) or not method:
                raise StoreError("INVALID_REQUEST", "method required")
            result = self.dispatch(method, request.get("params") or {})
            if is_notification:
                return None
            return {"jsonrpc": "2.0", "id": req_id, "result": result}
        except StoreError as exc:
            if is_notification:
                return None
            code = {"METHOD_NOT_FOUND": -32601, "INVALID_PARAMS": -32602, "INVALID_REQUEST": -32600}.get(exc.code, -32000)
            return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": exc.message}}
        except Exception as exc:  # noqa: BLE001
            if is_notification:
                return None
            return {"jsonrpc": "2.0", "id": req_id, "error": {"code": -32000, "message": str(exc)}}


def serve(db_path, actor="rpc-user", stdin=None, stdout=None):
    store = Store(db_path)
    server = RpcServer(store, actor)
    stdin = stdin or sys.stdin
    stdout = stdout or sys.stdout
    try:
        for line in stdin:
            line = line.strip()
            if not line:
                continue
            try:
                request = json.loads(line)
            except json.JSONDecodeError as exc:
                stdout.write(json.dumps({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": str(exc)}}) + "\n")
                stdout.flush()
                continue
            response = server.handle(request)
            if response is not None:
                stdout.write(json.dumps(response, ensure_ascii=False) + "\n")
                stdout.flush()
    finally:
        store.close()


def main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--db", required=True)
    parser.add_argument("--actor", default="rpc-user")
    args = parser.parse_args(argv)
    serve(args.db, args.actor)


if __name__ == "__main__":
    main()
