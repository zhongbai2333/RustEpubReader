package com.zhongbai233.epub.reader.viewmodel

import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.util.resolveResumeChapter
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import java.io.File

/** Published together on Main, after the resume chapter has been decoded successfully. */
internal data class OpenedBook(
    val book: EpubBook,
    val entry: BookEntry,
    val position: ReaderLocation,
    val reviewIndices: Set<Int>,
    val reviews: Map<Int, Int>,
)

internal class BookOpener(
    private val scope: CoroutineScope,
    private val library: Library,
    private val dataDir: String,
    private val awaitStartup: suspend () -> Unit,
    private val reportError: (String?) -> Unit,
    private val publish: (OpenedBook) -> Unit,
) {
    private val session = BookOpeningSession { RustBridge.cancelBookOpen(it) }
    private val json = Json { ignoreUnknownKeys = true }
    val canResumeAtStartup get() = session.generation == 0
    var message by mutableStateOf<String?>(null)
        private set
    val busy get() = message != null

    fun cancel() {
        session.cancel()
        message = null
    }

    fun run(
        label: String = I18n.t("common.opening_book"),
        failureKey: String = "common.error_open_failed_detail",
        operation: suspend () -> Unit,
    ) {
        cancel()
        val generation = session.generation
        message = label
        reportError(null)
        session.job = scope.launch {
            try {
                awaitStartup()
                operation()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                if (generation == session.generation) reportError(I18n.tf(failureKey, failure.message.orEmpty()))
            } finally {
                if (generation == session.generation) message = null
            }
        }
    }

    fun showImportProgress(index: Int, count: Int) {
        message = I18n.tf("common.importing_progress", index.toString(), count.toString())
    }

    suspend fun open(file: File, requestedChapter: Int = 0) {
        val ticket = RustBridge.beginBookOpen()
        session.started(ticket)
        try {
            val prepared = withContext(Library.disk) { prepare(file, requestedChapter, ticket) }
            currentCoroutineContext().ensureActive()
            if (session.ticket == ticket) publish(prepared)
        } finally {
            try {
                RustBridge.finishBookOpen(ticket)
            } finally {
                session.finished(ticket)
            }
        }
    }

    private suspend fun prepare(file: File, requestedChapter: Int, ticket: Long): OpenedBook {
        check(file.isFile) { I18n.t("common.error_read_file_failed") }
        // Registration also resolves duplicate documents selected through the system file picker.
        val existing = library.books.firstOrNull { it.uri == file.absolutePath }
        val entry = existing ?: library.registerBook(
            "", file.absolutePath,
            resolveResumeChapter(null, requestedChapter),
        )
        val path = entry.uri
        val chapter = resolveResumeChapter(entry.lastChapter, requestedChapter)
        currentCoroutineContext().ensureActive()
        val raw = RustBridge.openBookCancellable(path, ticket, chapter)
            ?: error(I18n.t("reader.error_epub_read_failed"))
        val metadata = json.decodeFromString<BookMetadataDto>(raw)
        check(metadata.chapterCount > 0) { I18n.t("reader.error_epub_read_failed") }
        currentCoroutineContext().ensureActive()
        val chapters = LazyChapterList(metadata.chapterCount) { index ->
            val data = RustBridge.getChapter(path, index) ?: error(I18n.t("reader.error_epub_read_failed"))
            val dto = json.decodeFromString<ChapterDto>(data)
            Chapter(dto.title, dto.blocks, dto.sourceHref, dto.images)
        }
        val index = chapter.coerceIn(chapters.indices)
        val initial = chapters.checked(index)
        val position = resumeLocation(entry, index, initial)
        val cover = if (metadata.hasCover) RustBridge.getCover(path)?.let { Base64.decode(it, Base64.DEFAULT) } else null
        val book = EpubBook(
            title = metadata.title, chapters = chapters, toc = metadata.toc.map { it.title to it.chapterIndex },
            coverData = cover, chapterTitles = metadata.chapterTitles,
        )
        currentCoroutineContext().ensureActive()
        RustBridge.recordBookOpened(dataDir, path)
        if (entry.lastChapterTitle != initial.title || entry.title.isBlank()) {
            library.registerBook(book.title, path, index, initial.title)
        }
        library.reload()
        return OpenedBook(
            book, entry, position, metadata.reviewChapterIndices.toSet(),
            metadata.chapterReviews.associate { it.main to it.review },
        )
    }
}
