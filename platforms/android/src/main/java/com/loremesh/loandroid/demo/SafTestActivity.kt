package com.loremesh.loandroid.demo

import android.app.Activity
import android.content.Intent
import android.provider.DocumentsContract
import android.net.Uri
import android.os.Bundle

class SafTestActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SafBridge.finished = false
        val initial = Uri.parse(intent.getStringExtra("initial_uri") ?: return finish())
        val picker = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or Intent.FLAG_GRANT_PREFIX_URI_PERMISSION)
            putExtra(DocumentsContract.EXTRA_INITIAL_URI, initial)
        }
        startActivityForResult(picker, 1)
    }
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        if (requestCode == 1 && resultCode == RESULT_OK && uri != null) {
            try {
                contentResolver.takePersistableUriPermission(uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                SafBridge.uriString = uri.toString()
                SafBridge.granted = true
                getSharedPreferences("lo_saf", MODE_PRIVATE).edit().putString("uri", uri.toString()).commit()
            } catch (e: Exception) {
                SafBridge.granted = false
                SafBridge.uriString = "ERROR:${e.message}"
            }
        } else {
            SafBridge.granted = false
            SafBridge.uriString = "CANCELLED:$resultCode"
        }
        SafBridge.finished = true
        finish()
    }
}
