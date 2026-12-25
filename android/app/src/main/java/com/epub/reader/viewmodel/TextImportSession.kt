package com.zhongbai233.epub.reader.viewmodel

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.i18n.I18n
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class TxtChapterPreview(
    val title: String,
    val lineStart: Int,
    val charCount: Int,
    val isHeading: Boolean = true,
    val excerpt: String = "",
)

internal class TextImportSession(
    private val scope: CoroutineScope,
    private val booksDir: String,
    private val openBook: (String) -> Unit,
) {
    private var source by mutableStateOf<File?>(null)
    private var releaseSource: (() -> Unit)? = null
    val visible get() = source != null
    var title by mutableStateOf("")
    var author by mutableStateOf("")
    var regex by mutableStateOf("")
        private set
    var heuristic by mutableStateOf(true)
        private set
    var previews by mutableStateOf<List<TxtChapterPreview>>(emptyList())
        private set
    var converting by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var excluded by mutableStateOf<Set<Int>>(emptySet())
        private set
    private var included = emptySet<Int>()
    var query by mutableStateOf("")
    var hits by mutableStateOf<List<TxtChapterPreview>>(emptyList())
        private set
    var headingCount by mutableIntStateOf(0)
        private set
    var chapterCount by mutableIntStateOf(0)
        private set
    var analyzing by mutableStateOf(false)
        private set

    private var previewJob: Job? = null
    private var searchJob: Job? = null
    private var conversionJob: Job? = null
    private val workLock = Mutex()

    fun open(file: File, name: String = file.nameWithoutExtension, onClose: () -> Unit = {}) {
        check(!converting) { I18n.t("common.importing_book") }
        close()
        source = file
        releaseSource = onClose
        title = name
        author = ""
        query = ""
        headingCount = 0
        chapterCount = 0
        setRule("", true)
    }

    private fun request(action: String) = JSONObject().put("op", "txt").put("action", action)
        .put("path", checkNotNull(source).absolutePath).put("use_heuristic", heuristic).put("custom_regex", regex)
        .put("excluded_lines", JSONArray(excluded.toList())).put("included_lines", JSONArray(included.toList()))

    private suspend fun execute(request: JSONObject) = withContext(Dispatchers.IO) {
        workLock.withLock {
            val result = JSONObject(RustBridge.readingTools(request.toString()) ?: error(I18n.t("common.error_conversion_failed")))
            check(result.optBoolean("ok")) { result.optString("error") }
            result
        }
    }

    private fun rows(array: JSONArray, limit: Int = array.length()) = List(minOf(array.length(), limit)) { index ->
        val item = array.getJSONObject(index)
        TxtChapterPreview(
            item.getString("title"), item.getInt("line_start"), item.optInt("char_count"),
            item.optBoolean("is_heading"), item.optString("excerpt"),
        )
    }

    private fun runTask(work: suspend () -> Unit) = scope.launch {
        try {
            work()
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            ensureActive()
            error = failure.message ?: I18n.t("common.error_conversion_failed")
        }
    }

    fun setHeading(line: Int, selected: Boolean) {
        excluded = if (selected) excluded - line else excluded + line
        refresh()
    }

    fun addHeading(line: Int) {
        included = included + line
        setHeading(line, true)
    }

    fun setRule(regex: String = this.regex, heuristic: Boolean = this.heuristic) {
        this.regex = regex
        this.heuristic = heuristic
        excluded = emptySet()
        included = emptySet()
        previews = emptyList()
        searchJob?.cancel()
        hits = emptyList()
        refresh()
    }

    fun search() {
        if (!visible || converting) return
        searchJob?.cancel()
        val term = query
        val request = request("lines").put("query", term)
        searchJob = runTask {
            val result = execute(request).getJSONArray("result")
            if (query == term) hits = rows(result, 80)
        }
    }

    fun refresh() {
        if (!visible || converting) return
        previewJob?.cancel()
        analyzing = true
        error = null
        val request = request("analyze")
        previewJob = runTask {
            try {
                delay(250)
                val result = execute(request).getJSONObject("result")
                val entries = withContext(Dispatchers.Default) { rows(result.getJSONArray("chapters")) }
                val unchecked = previews.filter { it.lineStart in excluded }
                headingCount = result.getInt("heading_count")
                chapterCount = result.getInt("chapter_count")
                previews = (unchecked + entries).distinctBy { it.lineStart }.sortedBy { it.lineStart }
            } finally {
                // An obsolete request must not enable conversion during the next analysis.
                if (currentCoroutineContext().isActive) analyzing = false
            }
        }
    }

    fun convert() {
        if (!visible || converting || analyzing || error != null) return
        val request = request("convert").put("directory", booksDir).put("title", title).put("author", author)
        searchJob?.cancel()
        converting = true
        conversionJob = runTask {
            val path = try {
                execute(request).getJSONObject("result").getString("epubPath")
            } finally {
                converting = false
            }
            conversionJob = null
            close()
            openBook(path)
        }
    }

    fun dismiss() {
        if (!converting) close()
    }

    fun close() {
        previewJob?.cancel()
        searchJob?.cancel()
        conversionJob?.cancel()
        releaseSource?.invoke()
        releaseSource = null
        source = null
        analyzing = false
        converting = false
        previews = emptyList()
        hits = emptyList()
    }
}
