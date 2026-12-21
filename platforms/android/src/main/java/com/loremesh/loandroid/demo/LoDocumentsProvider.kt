package com.loremesh.loandroid.demo

import android.database.Cursor
import android.database.MatrixCursor
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsProvider

class LoDocumentsProvider : DocumentsProvider() {
    companion object { const val ROOT_ID = "root"; const val WORKSPACE_ID = "workspace" }
    override fun onCreate(): Boolean = true
    override fun queryRoots(projection: Array<out String>?): Cursor {
        val cols = projection ?: arrayOf(DocumentsContract.Root.COLUMN_ROOT_ID, DocumentsContract.Root.COLUMN_TITLE,
            DocumentsContract.Root.COLUMN_FLAGS, DocumentsContract.Root.COLUMN_DOCUMENT_ID)
        val c = MatrixCursor(cols)
        c.newRow().add(DocumentsContract.Root.COLUMN_ROOT_ID, ROOT_ID)
            .add(DocumentsContract.Root.COLUMN_TITLE, "LoTest")
            .add(DocumentsContract.Root.COLUMN_FLAGS, DocumentsContract.Root.FLAG_LOCAL_ONLY or DocumentsContract.Root.FLAG_SUPPORTS_CREATE or DocumentsContract.Root.FLAG_SUPPORTS_IS_CHILD)
            .add(DocumentsContract.Root.COLUMN_DOCUMENT_ID, ROOT_ID)
        return c
    }
    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val cols = projection ?: arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_FLAGS)
        val c = MatrixCursor(cols); addRow(c, documentId); return c
    }
    private fun addRow(c: MatrixCursor, id: String) {
        val isRoot = id == ROOT_ID
        val mime = if (isRoot) DocumentsContract.Document.MIME_TYPE_DIR else DocumentsContract.Document.MIME_TYPE_DIR
        c.newRow().add(DocumentsContract.Document.COLUMN_DOCUMENT_ID, id)
            .add(DocumentsContract.Document.COLUMN_DISPLAY_NAME, if (isRoot) "LoTest" else "workspace")
            .add(DocumentsContract.Document.COLUMN_MIME_TYPE, mime)
            .add(DocumentsContract.Document.COLUMN_FLAGS, DocumentsContract.Document.FLAG_DIR_SUPPORTS_CREATE or DocumentsContract.Document.FLAG_SUPPORTS_WRITE)
    }
    override fun queryChildDocuments(parentDocumentId: String, projection: Array<out String>?, sortOrder: String?): Cursor {
        val cols = projection ?: arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE, DocumentsContract.Document.COLUMN_FLAGS)
        val c = MatrixCursor(cols)
        if (parentDocumentId == ROOT_ID) addRow(c, WORKSPACE_ID)
        return c
    }
    override fun findDocumentPath(parentDocumentId: String?, childDocumentId: String): DocumentsContract.Path {
        val ids = if (childDocumentId == WORKSPACE_ID) listOf(ROOT_ID, WORKSPACE_ID) else listOf(ROOT_ID)
        return DocumentsContract.Path(ROOT_ID, ids)
    }
    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean =
        parentDocumentId == ROOT_ID && documentId == WORKSPACE_ID
    override fun openDocument(documentId: String, mode: String, signal: CancellationSignal?): ParcelFileDescriptor {
        throw UnsupportedOperationException("read/write not used by tree grant test")
    }
}
