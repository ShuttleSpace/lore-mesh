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
lo_string_free(&caps)
var task: OpaquePointer?
check(lo_task_create(ctx!, &task) == LO_STATUS_OK, "task create")
check(lo_task_begin(task!) == LO_STATUS_OK, "task begin")
check(lo_task_cancel(task!) == LO_STATUS_OK, "task cancel requested from running")
var state: UInt8 = 255
check(lo_task_query(task!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_CANCEL_REQUESTED.rawValue), "task state CANCEL_REQUESTED")
check(lo_task_cancel(task!) == LO_STATUS_OK, "task cancel confirm")
check(lo_task_query(task!, &state, 1) == LO_STATUS_OK && state == UInt8(LO_TASK_CANCELLED.rawValue), "task state CANCELLED")
check(lo_task_release(task!) == LO_STATUS_OK, "task release")
lo_context_destroy(ctx)
print("IOS_SMOKE PASS simulator lifecycle/threading/cancel")
