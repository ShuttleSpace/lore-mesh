import Foundation
import LoFFI

func check(_ cond: Bool, _ name: String) {
  guard cond else { print("IOS_SMOKE FAIL: \(name)"); exit(1) }
  print("PASS \(name)")
}
let abi = lo_abi_version()
check(abi == 1, "ABI version query = 1")
check(String(cString: lo_contract_version()) == "1.0.0", "contract version query = 1.0.0")
var ctx: OpaquePointer?
check(lo_context_create(&ctx) == LO_STATUS_OK && ctx != nil, "context create")
var caps = lo_string_t()
check(lo_context_capabilities(ctx!, &caps) == LO_STATUS_OK && caps.len > 0, "capabilities JSON non-empty")
let capData = Data(bytes: caps.ptr, count: caps.len)
let capObj = try! JSONSerialization.jsonObject(with: capData) as! [String: Any]
let capMap = capObj["capabilities"] as! [String: Any]
check(capMap["task"] as? String == "stable" && capMap["runtime"] as? String == "stable", "capabilities task/runtime stable")
check(capMap["uri"] as? String == "none", "capabilities uri declared")
lo_string_free(&caps)
var task: OpaquePointer?
check(lo_task_create(ctx!, &task) == LO_STATUS_OK, "task create")
check(lo_task_begin(task!) == LO_STATUS_OK, "task begin")
var state: UInt8 = 255
check(lo_task_query(task!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_RUNNING.rawValue), "task state RUNNING")
check(lo_task_query(task!, &state, 0) == LO_STATUS_INVALID_ARGUMENT, "query rejects zero-length output")
check(lo_task_cancel(task!) == LO_STATUS_OK, "task cancel requested from running")
check(lo_task_query(task!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_CANCEL_REQUESTED.rawValue), "task state CANCEL_REQUESTED")
check(lo_task_cancel(task!) == LO_STATUS_OK, "task cancel confirm")
check(lo_task_query(task!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_CANCELLED.rawValue), "task state CANCELLED")
check(lo_task_cancel(task!) == LO_STATUS_CONFLICT, "cancel from terminal CANCELLED is conflict")
check(lo_task_complete(task!) == LO_STATUS_CONFLICT, "complete after cancel is conflict")
check(lo_task_retain(task!) == LO_STATUS_OK, "task retain")
check(lo_task_release(task!) == LO_STATUS_OK, "task release")
check(lo_task_release(task!) == LO_STATUS_OK, "release idempotent")
check(lo_task_retain(task!) == LO_STATUS_NOT_FOUND, "released handle rejected")
var task2: OpaquePointer?
check(lo_task_create(ctx!, &task2) == LO_STATUS_OK, "second task create")
check(lo_task_begin(task2!) == LO_STATUS_OK, "second task begin")
check(lo_task_complete(task2!) == LO_STATUS_OK, "second task complete")
check(lo_task_query(task2!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_COMPLETED.rawValue), "second task COMPLETED")
check(lo_task_release(task2!) == LO_STATUS_OK, "second task release")
lo_context_destroy(ctx)
check(lo_task_create(ctx, &task) == LO_STATUS_NOT_FOUND, "destroyed context rejected")
print("IOS_SMOKE PASS simulator lifecycle/threading/cancel")
