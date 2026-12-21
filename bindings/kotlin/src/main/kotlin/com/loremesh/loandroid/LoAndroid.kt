package com.loremesh.loandroid

import android.content.ContentResolver
import android.content.Intent
import android.net.Uri

/** Kotlin wrapper over the Lo Android JNI bridge (ABI 1). */
enum class TaskState(val code: Int) {
    UNKNOWN(255), CREATED(0), VALIDATING(1), PLANNED(2), RUNNING(3),
    PAUSE_REQUESTED(4), PAUSED(5), CANCEL_REQUESTED(6), CANCELLED(7),
    FAILED_RETRYABLE(8), FAILED_PERMANENT(9), PARTIAL_SUCCESS(10),
    OUTCOME_UNKNOWN(11), COMPLETED(12), REJECTED(13), EXPIRED(14);
    companion object { fun from(code: Int) = entries.firstOrNull { it.code == code } ?: UNKNOWN }
}

abstract class LoCloseable : AutoCloseable { abstract override fun close() }

class LoTask internal constructor(val nativeHandle: Long) : LoCloseable() {
    override fun close() { LoAndroid.nativeTaskRelease(nativeHandle) }
    fun begin() = LoAndroid.nativeTaskBegin(nativeHandle)
    fun cancel(): Int = LoAndroid.nativeTaskCancel(nativeHandle)
    fun state(): TaskState = TaskState.from(LoAndroid.nativeTaskState(nativeHandle))
    fun runBackground(): Boolean = LoAndroid.nativeRunBackground(nativeHandle) == 1
}

class LoContext internal constructor(val nativeHandle: Long) : LoCloseable() {
    override fun close() { LoAndroid.nativeDestroyContext(nativeHandle) }
    fun capabilitiesJson(): String = LoAndroid.nativeCapabilities(nativeHandle)
    fun createTask(): LoTask = LoTask(LoAndroid.nativeCreateTask(nativeHandle))
}

object LoAndroid {
    init { System.loadLibrary("lo_jni") }
    external fun nativeAbiVersion(): Int
    external fun nativeContractVersion(): String
    external fun nativeCreateContext(): Long
    external fun nativeDestroyContext(ctx: Long)
    external fun nativeCapabilities(ctx: Long): String
    external fun nativeCreateTask(ctx: Long): Long
    external fun nativeTaskBegin(task: Long)
    external fun nativeTaskCancel(task: Long): Int
    external fun nativeTaskState(task: Long): Int
    external fun nativeTaskRelease(task: Long)
    external fun nativeRunBackground(task: Long): Int
    fun abiVersion(): Int = nativeAbiVersion()
    fun contractVersion(): String = nativeContractVersion()
    fun openContext(): LoContext = LoContext(nativeCreateContext())
}

/** SAF persistable grant helper; lifecycle is explicit and revocable. */
class SafGrantStore(private val resolver: ContentResolver) {
    fun take(uri: Uri) {
        resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
    }
    fun has(uri: Uri): Boolean = resolver.persistedUriPermissions.any {
        it.uri == uri && it.isReadPermission && it.isWritePermission
    }
    fun revoke(uri: Uri) {
        resolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
    }
    fun persisted(): List<Uri> = resolver.persistedUriPermissions.map { it.uri }
}
