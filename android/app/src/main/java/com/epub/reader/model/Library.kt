package com.zhongbai233.epub.reader.model

import android.content.Context
import com.zhongbai233.epub.reader.RustBridge
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.json.Json
import kotlinx.coroutines.Dispatchers
import org.json.JSONObject

/**
 * Android 端书库管理器（Rust 驱动版）
 * - 所有持久化/迁移/去重/uuid.json 写入均交由 Rust core 统一处理
 * - Kotlin 仅保留轻量状态与 UI 友好接口
 */
class Library(private val context: Context, loadImmediately: Boolean = true) {

    private val json = Json { ignoreUnknownKeys = true; prettyPrint = true }
    private val dataDir: String
        get() = context.filesDir.absolutePath

    companion object {
        // One FIFO for local writes, sync application and shelf reads, including
        // across activity recreation. Never put network work on this dispatcher.
        @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
        internal val disk = Dispatchers.IO.limitedParallelism(1)
    }

    internal data class Shelf(
        val books: List<BookEntry> = emptyList(),
        val classification: BookClassification = BookClassification(),
        val archive: List<JSONObject> = emptyList(),
        val archiveError: String? = null,
    )

    @Volatile internal var shelf = Shelf()
        private set
    val books get() = shelf.books

    init {
        if (loadImmediately) load()
    }

    fun reload() { load() }

    private fun load() {
        val payload = checkNotNull(RustBridge.loadLibrary(dataDir)) { "Unable to read library" }
        // Parse before publishing: failed loads retain the currently displayed shelf.
        val loaded = json.decodeFromString<List<BookEntry>>(payload).sortedByDescending { it.lastOpened }
        val reply = org.json.JSONObject(RustBridge.bookCategories(dataDir, "{}") ?: error("Missing categories"))
        check(reply.getBoolean("ok")) { reply.optString("error") }
        val archive = runCatching {
            val response = JSONObject(RustBridge.bookArchive(dataDir, "{}") ?: error("Missing archive"))
            check(response.getBoolean("ok")) { response.optString("error") }
            val values = response.getJSONArray("result")
            List(values.length()) { values.getJSONObject(it) }
        }
        shelf = Shelf(
            loaded, BookClassification.parse(reply.getJSONObject("result")),
            archive.getOrDefault(shelf.archive), archive.exceptionOrNull()?.message,
        )
    }

    /** Batch callers reload the shelf once after all native commits. */
    internal fun registerBook(
        title: String,
        uri: String,
        chapter: Int = 0,
        chapterTitle: String? = null,
    ): BookEntry {
        val result = RustBridge.addOrUpdateBook(
            dataDir,
            title,
            uri,
            chapter,
            chapterTitle ?: ""
        )

        return json.decodeFromString<BookEntry>(
            checkNotNull(result) { "Cannot save book" }
        )
    }

    fun rename(uri: String, title: String) {
        val result = org.json.JSONObject(RustBridge.renameBook(dataDir, uri, title) ?: error("Reader core returned no result"))
        check(result.optBoolean("ok")) { result.optString("error") }
        load()
    }

    fun removeByUri(uri: String): Boolean {
        val removed = RustBridge.removeBookByPath(dataDir, uri)
        if (removed) {
            load()
        }
        return removed
    }

    fun updatePosition(
        uri: String,
        chapter: Int,
        chapterTitle: String? = null,
        block: Int = 0,
        charOffset: Int,
        editedAt: Long,
    ) {
        val safeBlock = block.coerceAtLeast(0)
        val safeOffset = charOffset.coerceAtLeast(0)
        val recorded = RustBridge.updatePosition(
            dataDir,
            uri,
            chapter,
            chapterTitle ?: "",
            safeBlock,
            safeOffset,
            editedAt,
        )
        // Rust rejects an older event when a remote edit won during the queue wait.
        // Do not manufacture an in-memory position that was never committed.
        if (!recorded) return
        val idx = books.indexOfFirst { it.uri == uri }
        if (idx >= 0) {
            val previous = books[idx]
            val updated = previous.copy(
                lastChapter = chapter,
                lastBlock = safeBlock,
                lastCharOffset = safeOffset,
                lastChapterTitle = chapterTitle ?: previous.lastChapterTitle,
                lastOpened = if (previous.lastChapter != chapter || previous.lastBlock != safeBlock || previous.lastCharOffset != safeOffset) editedAt else previous.lastOpened
            )
            shelf = shelf.copy(books = books.toMutableList().also { it[idx] = updated })
        }
    }
}
