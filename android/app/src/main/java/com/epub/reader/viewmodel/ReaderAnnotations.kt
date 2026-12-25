package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.csc.CorrectionStatus
import com.zhongbai233.epub.reader.csc.CscBlockCorrection
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.*
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** Serialize edits and their readbacks. A reopened copy of the same book is a new session. */
internal class ReaderAnnotations(
    private val context: Context,
    private val scope: CoroutineScope,
    private val reportError: (String) -> Unit,
) {
    private class Session(val id: String, val book: EpubBook)
    private val root = context.filesDir.absolutePath
    private val edits = Mutex()
    private val json = Json { ignoreUnknownKeys = true }
    private var session: Session? = null
    var config by mutableStateOf<FullBookConfig?>(null)
        private set
    var panelVisible by mutableStateOf(false)

    fun attach(entry: BookEntry, book: EpubBook) {
        detach()
        session = Session(entry.id, book)
        scope.launch { reload() }
    }

    fun detach() {
        session = null
        panelVisible = false
        config = null
    }

    fun bookmarked(chapter: Int) = config?.bookmarks?.any { it.chapter == chapter } == true

    suspend fun reload() {
        val target = session ?: return
        update(target) {}
    }

    private suspend fun update(target: Session, write: (Session) -> Unit): Boolean = edits.withLock {
        try {
            val latest = withContext(Dispatchers.IO) {
                write(target)
                val data = checkNotNull(RustBridge.getBookConfig(root, target.id))
                json.decodeFromString<FullBookConfig>(data)
            }
            if (session === target) config = latest
            true
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            if (session === target) reportError(I18n.t("reader.error_save_book_failed"))
            false
        }
    }

    private fun edit(completed: (Boolean) -> Unit = {}, write: (Session) -> Unit) {
        val target = session ?: return completed(false)
        scope.launch {
            val success = update(target, write)
            if (session === target) completed(success)
        }
    }

    private fun command(id: String, action: String, fields: JSONObject = JSONObject()): JSONObject {
        val request = fields.put("action", action).put("id", id)
        val reply = JSONObject(checkNotNull(RustBridge.annotationTools(root, request.toString())))
        check(reply.getBoolean("ok")) { reply.optString("error") }
        return reply.getJSONObject("result")
    }

    fun toggleBookmark(chapter: Int) = edit { target ->
        checkNotNull(RustBridge.toggleBookmark(root, target.id, chapter))
    }

    fun removeBookmark(chapter: Int) = edit { target ->
        command(target.id, "remove_chapter_bookmarks", JSONObject().put("chapter", chapter))
    }

    fun addHighlight(chapter: Int, startBlock: Int, startOffset: Int, endBlock: Int, endOffset: Int, color: String, note: String? = null) =
        edit { target ->
            val blocks = target.book.chapters.checkedChapter(chapter).blocks
            val start = unicodeScalarOffset(readerSourceText(blocks[startBlock]), startOffset)
            val end = unicodeScalarOffset(readerSourceText(blocks[endBlock]), endOffset)
            val payload = JSONObject().put("chapter", chapter).put("start_block", startBlock)
                .put("start_offset", start).put("end_block", endBlock).put("end_offset", end).put("color", color)
            val id = checkNotNull(RustBridge.addHighlight(root, target.id, payload.toString()))
            if (!note.isNullOrBlank()) writeNote(target.id, id, note, null)
        }

    fun removeHighlight(id: String) = edit { target -> RustBridge.removeHighlight(root, target.id, id) }

    fun saveNote(
        highlightId: String,
        content: String,
        originalNote: String? = config?.notes?.firstOrNull { it.highlightId == highlightId }?.content,
        completed: (Boolean) -> Unit = {},
    ) = edit(completed) { target ->
        writeNote(target.id, highlightId, content, originalNote)
    }

    private fun writeNote(bookId: String, highlightId: String, content: String, originalNote: String?) {
        command(bookId, "note", JSONObject().put("highlight_id", highlightId)
            .put("content", content).put("original_note", originalNote ?: JSONObject.NULL))
    }

    fun saveCorrection(item: CscBlockCorrection, status: CorrectionStatus) = edit { target ->
        val payload = JSONObject().put("chapter", item.chapter).put("block_idx", item.blockIndex)
            .put("char_offset", item.scalarOffset).put("original", item.original)
            .put("corrected", item.corrected).put("status", status.name.lowercase())
        checkNotNull(RustBridge.upsertCorrection(root, target.id, payload.toString()))
    }

    suspend fun details(key: String): JSONObject {
        val target = checkNotNull(session)
        val result = edits.withLock {
            withContext(Dispatchers.IO) { command(target.id, "details", JSONObject().put("key", key)) }
        }
        if (session !== target) throw CancellationException("Reading session closed")
        return result
    }

    suspend fun export(): Uri? {
        val target = session ?: return null
        val uri = edits.withLock {
            withContext(Dispatchers.IO) {
                val document = command(target.id, "export")
                val name = document.getString("filename")
                check(name == File(name).name && name.endsWith(".md")) { "Invalid annotation export filename" }
                val dir = File(context.cacheDir, "exports/${UUID.randomUUID()}")
                check(dir.mkdirs()) { "Cannot create annotation export directory" }
                val file = File(dir, name)
                file.writeText(document.getString("markdown"))
                FileProvider.getUriForFile(context, "${context.packageName}.exports", file)
            }
        }
        return uri.takeIf { session === target }
    }
}
