package com.loremesh.loandroid.demo

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import java.io.File
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

object AutoSyncStore {
    private const val TAG = "LO_AUTOSYNC"
    const val PREFS = "lo_auto_sync"
    const val KEY_REPO = "repo_path"
    const val KEY_AUTO_SYNC = "auto_sync"
    const val KEY_STATUS = "status"
    const val KEY_MESSAGE = "message"
    const val KEY_UPDATED_AT = "updated_at"
    const val KEY_LAST_OUTPUT = "last_output"

    data class Snapshot(
        val repoPath: String,
        val autoSync: Boolean,
        val status: String,
        val message: String,
        val updatedAt: Long,
    )

    fun read(context: Context): Snapshot {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return Snapshot(
            prefs.getString(KEY_REPO, "") ?: "",
            prefs.getBoolean(KEY_AUTO_SYNC, false),
            prefs.getString(KEY_STATUS, "IDLE") ?: "IDLE",
            prefs.getString(KEY_MESSAGE, "No sync has run yet") ?: "",
            prefs.getLong(KEY_UPDATED_AT, 0),
        )
    }

    fun configure(context: Context, repoPath: String, autoSync: Boolean) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_REPO, repoPath.trim())
            .putBoolean(KEY_AUTO_SYNC, autoSync)
            .apply()
    }

    fun writeStatus(context: Context, status: String, message: String) {
        Log.i(TAG, "status=$status message=$message")
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_STATUS, status)
            .putString(KEY_MESSAGE, message)
            .putLong(KEY_UPDATED_AT, System.currentTimeMillis())
            .apply()
    }

    fun writeLastOutput(context: Context, output: String) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString(KEY_LAST_OUTPUT, output.takeLast(8_192))
            .apply()
    }
}

data class SyncOutcome(
    val successful: Boolean,
    val retryable: Boolean,
    val message: String,
    val busy: Boolean = false,
)

object AutoSyncRunner {
    private const val TAG = "LO_AUTOSYNC"
    private val running = AtomicBoolean(false)

    fun busy(): Boolean = running.get()

    fun sync(context: Context, repoPath: String): SyncOutcome {
        if (!running.compareAndSet(false, true)) {
            Log.i(TAG, "sync skipped: another run is active")
            return SyncOutcome(false, true, "A sync is already running", busy = true)
        }
        return try {
            Log.i(TAG, "sync start repo=$repoPath")
            AutoSyncStore.writeStatus(context, "RUNNING", "Syncing $repoPath")
            runSync(context, repoPath)
        } catch (error: Throwable) {
            Log.e(TAG, "sync threw", error)
            SyncOutcome(false, isRetryable(error.message ?: ""), error.message ?: "sync failed")
        } finally {
            running.set(false)
        }
    }

    private fun runSync(context: Context, repoPath: String): SyncOutcome {
        val repo = File(repoPath)
        if (repoPath.isBlank() || !File(repo, ".lore").isDirectory) {
            return SyncOutcome(false, false, "Repository path is not configured or has no .lore directory")
        }
        val nativeDir = File(context.applicationInfo.nativeLibraryDir)
        val lo = File(nativeDir, "liblo_cli.so")
        val lore = File(nativeDir, "liblore_cli.so")
        if (!lo.exists() || !lore.exists()) {
            return SyncOutcome(false, false, "Bundled lo/lore executables are missing")
        }
        val home = File(context.filesDir, "autosync-home").apply { mkdirs() }
        val log = File.createTempFile("lo-autosync-", ".log", context.cacheDir)
        return try {
            val argv = listOf(
                lo.absolutePath, "--json", "--repo", repo.absolutePath, "sync"
            )
            Log.i(TAG, "exec ${argv.joinToString(" ")}")
            val process = ProcessBuilder(argv)
                .directory(repo)
                .redirectErrorStream(true)
                .redirectOutput(log)
                .apply {
                    environment().putAll(
                        mapOf(
                            "HOME" to home.absolutePath,
                            "TMPDIR" to context.cacheDir.absolutePath,
                            "LO_LORE_BIN" to lore.absolutePath,
                            "LO_IDENTITY" to "android-ui@localhost",
                        )
                    )
                }
                .start()
            val finished = process.waitFor(120, TimeUnit.SECONDS)
            if (!finished) {
                process.destroyForcibly()
                Log.w(TAG, "sync timed out")
                AutoSyncStore.writeLastOutput(context, "TIMEOUT after 120s")
                return SyncOutcome(false, true, "Sync timed out after 120 seconds")
            }
            val output = log.readText().takeLast(4_096)
            AutoSyncStore.writeLastOutput(
                context,
                "exit=${process.exitValue()} output=$output",
            )
            Log.i(TAG, "exit=${process.exitValue()} output=$output")
            if (process.exitValue() == 0 && output.contains("\"ok\":true")) {
                SyncOutcome(true, false, "Repository synchronized")
            } else {
                val retryable = output.contains("\"retryable\":true") || isRetryable(output)
                SyncOutcome(false, retryable, summarizeFailure(output, process.exitValue()))
            }
        } finally {
            log.delete()
        }
    }

    private fun summarizeFailure(output: String, exitCode: Int): String {
        val code = Regex("\"code\"\\s*:\\s*\"([^\"]+)\"").find(output)?.groupValues?.get(1)
        val message = Regex("\"message\"\\s*:\\s*\"([^\"]+)\"").find(output)?.groupValues?.get(1)
        return listOfNotNull(code, message).joinToString(": ").ifBlank {
            "sync exited with code $exitCode"
        }.take(500)
    }

    private fun isRetryable(text: String): Boolean {
        val lower = text.lowercase()
        return listOf(
            "retryable", "timeout", "timed out", "connection", "network", "unavailable",
            "temporarily", "503", "429", "slowdown"
        ).any { lower.contains(it) }
    }
}

object AutoSyncScheduler {
    const val PERIODIC_JOB_ID = 5101
    private const val PERIOD_MS = 15 * 60 * 1000L

    private fun scheduler(context: Context): JobScheduler =
        context.getSystemService(JobScheduler::class.java)

    fun schedulePeriodic(context: Context): Boolean {
        val component = ComponentName(context, SyncJobService::class.java)
        val job = JobInfo.Builder(PERIODIC_JOB_ID, component)
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .setPersisted(true)
            .setPeriodic(PERIOD_MS)
            .setBackoffCriteria(30_000L, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
            .build()
        return scheduler(context).schedule(job) == JobScheduler.RESULT_SUCCESS
    }

    fun cancelPeriodic(context: Context) {
        scheduler(context).cancel(PERIODIC_JOB_ID)
    }

    fun isPeriodicScheduled(context: Context): Boolean =
        scheduler(context).getPendingJob(PERIODIC_JOB_ID) != null
}

class SyncJobService : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        val repo = AutoSyncStore.read(this).repoPath
        Log.i("LO_AUTOSYNC", "job start repo=$repo")
        if (repo.isBlank()) {
            AutoSyncStore.writeStatus(this, "FAILED", "Repository path is not configured")
            return false
        }
        Thread {
            val outcome = AutoSyncRunner.sync(this, repo)
            Log.i("LO_AUTOSYNC", "job finish ok=${outcome.successful} message=${outcome.message}")
            if (!outcome.busy) {
                if (outcome.successful) {
                    AutoSyncStore.writeStatus(this, "SUCCEEDED", outcome.message)
                } else {
                    AutoSyncStore.writeStatus(
                        this,
                        if (outcome.retryable) "RETRYING" else "FAILED",
                        outcome.message,
                    )
                }
            }
            Handler(Looper.getMainLooper()).post {
                jobFinished(params, !outcome.successful && outcome.retryable)
            }
        }.start()
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        Log.i("LO_AUTOSYNC", "job stop")
        AutoSyncStore.writeStatus(this, "RETRYING", "Background sync was interrupted")
        return true
    }
}
