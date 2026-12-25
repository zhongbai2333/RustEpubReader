package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.Library
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.InputStream

/** Only files created here can be handed to the TXT editor for deferred deletion. */
internal class StagedImport(private val directory: File) {
    private var owned: File? = null

    suspend fun <T> useSource(
        extension: String,
        source: () -> InputStream,
        process: suspend (File) -> T,
    ): T {
        try {
            val file = withContext(Dispatchers.IO) {
                directory.mkdirs()
                val destination = File.createTempFile("import_", ".$extension", directory)
                // Record ownership before opening the provider. Cancellation can discard
                // the return value of withContext even after the copy succeeded.
                owned = destination
                source().use { input ->
                    destination.outputStream().use { output ->
                        val buffer = ByteArray(128 * 1024)
                        while (true) {
                            currentCoroutineContext().ensureActive()
                            val count = input.read(buffer)
                            if (count < 0) break
                            output.write(buffer, 0, count)
                        }
                    }
                }
                destination
            }
            return process(file)
        } finally {
            owned?.delete()
            owned = null
        }
    }

    fun handOff() { owned = null }
}

internal class ImportSummary {
    var imported = 0
    var skippedText = 0
    var failures = 0
    var firstFailure: String? = null
        private set

    suspend fun attempt(import: suspend () -> Unit) {
        try {
            import()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            currentCoroutineContext().ensureActive()
            failures++
            if (firstFailure == null) firstFailure = error.message ?: I18n.t("common.error_unknown")
        }
    }

    fun message() = buildList {
        if (imported > 0) add(I18n.tf("common.imported_books_count", imported.toString()))
        if (skippedText > 0) add(I18n.tf("common.skipped_txt_count", skippedText.toString()))
        if (failures > 0) add(I18n.tf("common.failed_count", failures.toString()))
    }.joinToString("，")
}

internal typealias OpenTextDocument = (file: File, title: String, onClose: () -> Unit) -> Unit

internal class LibraryImporter(private val context: Context, private val library: Library) {
    private val dataDir = context.filesDir
    private val directory = File(context.cacheDir, "imports")
    private val resolver get() = context.contentResolver

    private data class Source(val title: String, val text: Boolean)

    private suspend fun describe(uri: Uri) = withContext(Dispatchers.IO) {
        val column = OpenableColumns.DISPLAY_NAME
        val displayName = runCatching {
            resolver.query(uri, arrayOf(column), null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(cursor.getColumnIndexOrThrow(column)) else null
            }
        }.getOrNull() ?: uri.lastPathSegment.orEmpty()
        val text = displayName.endsWith(".txt", true) || runCatching { resolver.getType(uri) }.getOrNull() == "text/plain"
        Source(displayName.substringAfterLast('/').substringBeforeLast('.'), text)
    }

    private fun read(uri: Uri) = resolver.openInputStream(uri)
        ?: error(I18n.t("common.error_read_file_failed"))

    /** Only the single-document picker transfers ownership to the TXT editor. */
    private suspend fun process(
        uri: Uri, source: Source,
        text: OpenTextDocument,
        epub: suspend (File) -> Unit,
    ) {
        val staged = StagedImport(directory)
        staged.useSource(if (source.text) "txt" else "epub", { read(uri) }) { file ->
            if (source.text) {
                text(file, source.title) { file.delete() }
                staged.handOff()
            } else epub(file)
        }
    }

    suspend fun open(uri: Uri, text: OpenTextDocument, epub: suspend (File) -> Unit) =
        process(uri, describe(uri), text, epub)

    private fun register(file: File, fallback: String): String {
        val title = runCatching {
            RustBridge.readEpubMetadata(file.absolutePath)?.let { JSONObject(it).optString("title") }
        }.getOrNull()?.takeIf { it.isNotBlank() } ?: fallback.ifBlank { "Untitled" }
        return library.registerBook(title, file.absolutePath).uri
    }

    /** Refresh on IO. A file that disappears during scanning must not hide the rest of the shelf. */
    suspend fun reloadAndScan(): ImportSummary {
        library.reload()
        val summary = ImportSummary()
        val dir = File(dataDir, "books")
        val files = dir.listFiles { file -> file.isFile && file.extension.equals("epub", true) } ?: return summary
        if (files.isEmpty()) return summary
        val known = library.books.mapTo(mutableSetOf()) { it.uri }
        val archive = JSONObject(RustBridge.bookArchive(dataDir.absolutePath, "{}") ?: return summary)
        if (!archive.optBoolean("ok")) return summary
        val entries = archive.getJSONArray("result")
        for (index in 0 until entries.length()) {
            entries.getJSONObject(index).optJSONObject("entry")?.optString("path")?.let(known::add)
        }
        try {
            for (file in files) {
                if (file.absolutePath in known) continue
                currentCoroutineContext().ensureActive()
                summary.attempt {
                    known.add(register(file, file.nameWithoutExtension))
                    summary.imported++
                }
            }
        } finally {
            if (summary.imported > 0) library.reload()
        }
        return summary
    }

    suspend fun importBatch(
        uris: List<Uri>,
        progress: (Int) -> Unit,
        text: OpenTextDocument,
    ): ImportSummary {
        val summary = ImportSummary()
        try {
            uris.forEachIndexed { index, uri ->
                currentCoroutineContext().ensureActive()
                progress(index + 1)
                summary.attempt {
                    val source = describe(uri)
                    if (source.text && uris.size > 1) {
                        summary.skippedText++
                        return@attempt
                    }
                    process(uri, source, text) { file ->
                        withContext(Library.disk) {
                            register(file, source.title)
                            summary.imported++
                        }
                    }
                }
            }
        } finally {
            if (summary.imported > 0) withContext(NonCancellable + Library.disk) { library.reload() }
        }
        return summary
    }
}
