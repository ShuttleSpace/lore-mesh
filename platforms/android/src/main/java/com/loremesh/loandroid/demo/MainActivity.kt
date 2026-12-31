package com.loremesh.loandroid.demo

import android.app.Activity
import android.graphics.Color
import android.os.Bundle
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import java.text.DateFormat
import java.util.Date
import java.util.concurrent.Executors

class MainActivity : Activity() {
    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var repoInput: EditText
    private lateinit var autoSyncCheck: CheckBox
    private lateinit var statusView: TextView
    private lateinit var detailView: TextView
    private lateinit var scheduleView: TextView
    private lateinit var syncButton: Button

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(48, 48, 48, 48)
        }
        content.addView(TextView(this).apply {
            text = "Lore Mesh mobile sync"
            textSize = 24f
        })
        content.addView(TextView(this).apply {
            text = "Repository path"
            setPadding(0, 32, 0, 8)
        })
        repoInput = EditText(this).apply {
            hint = "/path/to/repository"
            contentDescription = "repo_path_input"
            setSingleLine(true)
        }
        content.addView(repoInput)
        autoSyncCheck = CheckBox(this).apply {
            text = "Enable automatic sync"
            contentDescription = "enable_auto_sync"
        }
        content.addView(autoSyncCheck)
        content.addView(Button(this).apply {
            text = "Save and schedule"
            contentDescription = "save_schedule_button"
            setOnClickListener { saveAndSchedule() }
        })
        syncButton = Button(this).apply {
            text = "Sync now"
            contentDescription = "sync_now_button"
            setOnClickListener { runForegroundSync() }
        }
        content.addView(syncButton)
        content.addView(TextView(this).apply {
            text = "Sync state"
            setPadding(0, 32, 0, 8)
        })
        statusView = TextView(this).apply {
            contentDescription = "sync_status"
            textSize = 18f
        }
        content.addView(statusView)
        detailView = TextView(this).apply {
            contentDescription = "sync_detail"
            setPadding(0, 8, 0, 8)
        }
        content.addView(detailView)
        scheduleView = TextView(this).apply {
            contentDescription = "sync_schedule"
            textSize = 16f
        }
        content.addView(scheduleView)
        setContentView(ScrollView(this).apply { addView(content) })
        render()
    }

    override fun onResume() {
        super.onResume()
        if (::statusView.isInitialized) render()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun saveAndSchedule() {
        val enabled = autoSyncCheck.isChecked
        AutoSyncStore.configure(this, repoInput.text.toString(), enabled)
        if (enabled) {
            val scheduled = AutoSyncScheduler.schedulePeriodic(this)
            if (!scheduled) {
                AutoSyncStore.writeStatus(this, "FAILED", "JobScheduler rejected periodic scheduling")
            }
        } else {
            AutoSyncScheduler.cancelPeriodic(this)
        }
        render()
    }

    private fun runForegroundSync() {
        val repo = repoInput.text.toString().trim()
        AutoSyncStore.configure(this, repo, autoSyncCheck.isChecked)
        syncButton.isEnabled = false
        executor.execute {
            val outcome = AutoSyncRunner.sync(applicationContext, repo)
            if (!outcome.busy) {
                AutoSyncStore.writeStatus(
                    applicationContext,
                    if (outcome.successful) "SUCCEEDED"
                    else if (outcome.retryable) "RETRYING" else "FAILED",
                    outcome.message,
                )
            }
            runOnUiThread {
                syncButton.isEnabled = true
                render()
            }
        }
    }

    private fun render() {
        val snapshot = AutoSyncStore.read(this)
        if (!repoInput.hasFocus()) repoInput.setText(snapshot.repoPath)
        autoSyncCheck.isChecked = snapshot.autoSync
        statusView.text = snapshot.status
        statusView.setTextColor(
            if (snapshot.status == "FAILED") Color.rgb(180, 30, 30)
            else if (snapshot.status == "SUCCEEDED") Color.rgb(20, 120, 60)
            else Color.DKGRAY
        )
        val stamp = if (snapshot.updatedAt > 0) {
            DateFormat.getDateTimeInstance().format(Date(snapshot.updatedAt))
        } else "never"
        detailView.text = "${snapshot.message} · updated $stamp"
        scheduleView.text = if (AutoSyncScheduler.isPeriodicScheduled(this)) {
            "Background schedule: SCHEDULED (periodic, network required)"
        } else {
            "Background schedule: NOT SCHEDULED"
        }
    }
}
