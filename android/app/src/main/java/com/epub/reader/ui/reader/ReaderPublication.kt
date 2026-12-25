package com.zhongbai233.epub.reader.ui.reader

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.model.*
import kotlinx.coroutines.*
import kotlinx.serialization.json.Json

private val decoder = Json { ignoreUnknownKeys = true }

/** A floating reader can use this immutable snapshot after the full screen leaves composition. */
private class StyleSource(
    private val path: String,
    private val css: String,
    private val scripts: Boolean,
    private val events: Map<Int, List<Int>>,
) {
    fun load(index: Int): NativePresentation {
        val nodes = events[index].orEmpty().joinToString(",", "[", "]") { "{\"node\":$it}" }
        val result = RustBridge.nativePresentation(path, index, css, scripts, nodes)
        return result?.let { runCatching { decoder.decodeFromString<NativePresentation>(it) }.getOrNull() }
            ?: NativePresentation()
    }
}

internal class ReaderPublication(private val path: String, private val prefs: SharedPreferences) {
    private companion object { const val DEFAULT_CSS = "mixed" }
    var css by mutableStateOf(prefs.getString("$path.css", null) ?: DEFAULT_CSS)
        private set
    var scripts by mutableStateOf(prefs.getBoolean("$path.scripts", true))
        private set
    private var events = emptyMap<Int, List<Int>>()
    private var source by mutableStateOf(StyleSource(path, css, scripts, events))
    var presentations by mutableStateOf(emptyMap<Int, NativePresentation>())
        private set

    fun resetCss() = updateCss(DEFAULT_CSS)

    fun updateCss(value: String) {
        if (value == css) return
        css = value
        prefs.edit().putString("$path.css", value).apply()
        reset()
    }

    fun updateScripts(value: Boolean) {
        if (value == scripts) return
        scripts = value
        prefs.edit().putBoolean("$path.scripts", value).apply()
        events = emptyMap()
        reset()
    }

    private fun reset() {
        presentations = emptyMap()
        source = StyleSource(path, css, scripts, events)
    }

    fun record(chapter: Int, node: Int) {
        val previous = events[chapter].orEmpty()
        if (!scripts || previous.size >= 128) return
        events = events + (chapter to (previous + node))
        presentations = presentations - chapter
        source = StyleSource(path, css, scripts, events)
    }

    fun snapshot(): (Int) -> NativePresentation {
        val cached = presentations
        val loader = source
        return { index -> cached[index] ?: loader.load(index) }
    }

    @Composable
    fun styledBook(book: EpubBook, chapter: Int): EpubBook {
        val loader = source
        LaunchedEffect(loader, chapter) {
            presentations = presentations.filterKeys { it in chapter - 2..chapter + 3 }
            for (index in listOf(chapter, chapter - 1, chapter + 1, chapter + 2, chapter + 3)) {
                if (index !in book.chapters.indices || index in presentations) continue
                val styles = withContext(Dispatchers.IO) { loader.load(index) }
                if (source !== loader) return@LaunchedEffect
                presentations = presentations + (index to styles)
            }
        }
        return remember(publicationKey(book.chapters), presentations) {
            book.copy(chapters = NativeChapterList(book.chapters, presentations))
        }
    }
}

@Composable
internal fun rememberPublication(path: String): ReaderPublication {
    val context = LocalContext.current
    return remember(path, context) {
        ReaderPublication(path, context.getSharedPreferences("reader.layout", Context.MODE_PRIVATE))
    }
}

@Composable
internal fun ReaderPublication.linkHandler(
    path: String, book: EpubBook, chapter: Int, reviewChapters: Set<Int>,
    openReview: (Int, String?) -> Unit, jump: (Int) -> Unit, showNote: (NativeNote) -> Unit,
): (String) -> Unit = key(path, chapter) {
    val handler = LocalUriHandler.current
    val scope = rememberCoroutineScope()
    var task by remember { mutableStateOf<Job?>(null) }
    val follow: (String) -> Unit = { raw ->
        val link = raw.trim()
        task?.cancel()
        when {
            link.isBlank() || link.startsWith("#") -> Unit
            link.startsWith("reader-note:") -> task = scope.launch {
                val note = withContext(Dispatchers.IO) {
                    RustBridge.nativeNote(path, chapter, link.removePrefix("reader-note:"))?.let {
                        runCatching { decoder.decodeFromString<NativeNote>(it) }.getOrNull()
                    }
                }
                note?.let(showNote)
            }
            link.startsWith("reader-event:") ->
                link.removePrefix("reader-event:").toIntOrNull()?.let { record(chapter, it) }
            else -> task = scope.launch {
                val external = listOf("https://", "http://", "mailto:", "tel:").any { link.startsWith(it, true) }
                val target = if (external) -1 else withContext(Dispatchers.IO) {
                    val relative = normalizeInternalHref(link)
                    if (relative.isBlank()) return@withContext -1
                    book.chapters.indexOfFirst { item ->
                        ensureActive()
                        val src = item.sourceHref?.let(::normalizeInternalHref) ?: return@indexOfFirst false
                        src == relative || src.endsWith("/$relative") || relative.endsWith("/$src")
                    }
                }
                when {
                    target < 0 -> runCatching { handler.openUri(link) }
                    target in reviewChapters -> openReview(target, extractAnchorFromHref(link))
                    else -> jump(target)
                }
            }
        }
    }
    follow
}
