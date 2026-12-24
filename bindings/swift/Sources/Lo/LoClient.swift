import Foundation
import LoFFI

public enum LoRuntimeError: Error { case status(Int32), invalidState }

/// Thin Swift lifecycle wrapper over the stable Lo C ABI (LO_ABI_VERSION 1).
public final class LoRuntime {
  private let ctx: OpaquePointer
  public init() throws {
    var out: OpaquePointer?
    let st = lo_context_create(&out)
    guard st == LO_STATUS_OK, let c = out else { throw LoRuntimeError.status(Int32(st.rawValue)) }
    ctx = c
  }
  deinit { lo_context_destroy(ctx) }
  public static var abiVersion: UInt32 { lo_abi_version() }
  public static var contractVersion: String { String(cString: lo_contract_version()) }
  public func capabilitiesJSON() throws -> String {
    var s = lo_string_t()
    let st = lo_context_capabilities(ctx, &s)
    guard st == LO_STATUS_OK else { throw LoRuntimeError.status(Int32(st.rawValue)) }
    defer { lo_string_free(&s) }
    guard let p = s.ptr else { return "" }
    return String(decoding: UnsafeBufferPointer(start: UnsafeRawPointer(p).assumingMemoryBound(to: UInt8.self), count: s.len), as: UTF8.self)
  }
  public func createTask() throws -> LoTaskHandle {
    var out: OpaquePointer?
    let st = lo_task_create(ctx, &out)
    guard st == LO_STATUS_OK, let t = out else { throw LoRuntimeError.status(Int32(st.rawValue)) }
    return LoTaskHandle(task: t)
  }
}

public final class LoTaskHandle {
  private var task: OpaquePointer?
  init(task: OpaquePointer) { self.task = task }
  deinit { if let t = task { _ = lo_task_release(t) } }
  public func cancel() -> Int32 { guard let t = task else { return Int32(LO_STATUS_INVALID_ARGUMENT.rawValue) }; return Int32(lo_task_cancel(t).rawValue) }
  public func state() -> UInt8 {
    guard let t = task else { return 255 }
    var b: UInt8 = 255
    _ = lo_task_query(t, &b, 1)
    return b
  }
  public func run(background: Bool, callback: @escaping (Int32) -> Void) -> Int32 {
    guard let t = task else { return Int32(LO_STATUS_INVALID_ARGUMENT.rawValue) }
    let box = Unmanaged.passRetained(CallbackBox(callback)).toOpaque()
    let st = lo_task_run(t, { _, status, user in
      guard let user = user else { return }
      let b = Unmanaged<CallbackBox>.fromOpaque(user).takeRetainedValue()
      b.callback(Int32(status.rawValue))
    }, box, background ? 1 : 0)
    if st != LO_STATUS_OK { Unmanaged<CallbackBox>.fromOpaque(box).release() }
    return Int32(st.rawValue)
  }
}
private final class CallbackBox { let callback: (Int32) -> Void; init(_ callback: @escaping (Int32) -> Void) { self.callback = callback } }
