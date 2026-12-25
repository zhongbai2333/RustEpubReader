package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.epub.reader.csc.CscNativeLoader
import com.zhongbai233.epub.reader.csc.CscBlockCorrection
import com.zhongbai233.epub.reader.csc.CscEngine
import com.zhongbai233.epub.reader.csc.checkChapter
import com.zhongbai233.epub.reader.model.EpubBook
import com.zhongbai233.epub.reader.model.checkedChapter
import kotlinx.coroutines.*
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import kotlin.coroutines.EmptyCoroutineContext

internal class ReaderCorrections(
    private val context: Context,
    private val prefs: SharedPreferences,
    private val scope: CoroutineScope,
    private val reportError: () -> Unit,
) {
    private companion object {
        const val MODE = "csc_mode"
        const val THRESHOLD = "csc_threshold"
    }

    private val root = context.filesDir.absolutePath
    private val engine = CscEngine()
    // ONNX sessions must not be closed while a non-interruptible inference is running.
    @OptIn(ExperimentalCoroutinesApi::class)
    private val worker = Dispatchers.IO.limitedParallelism(1)
    private var checkJob: Job? = null
    private var loadJob: Job? = null
    private var book: EpubBook? = null
    private var chapter = -1

    var mode by mutableStateOf(prefs.getString(MODE, null) ?: "none")
        private set
    var threshold by mutableStateOf(prefs.getString(THRESHOLD, null) ?: "standard")
        private set
    var ready by mutableStateOf(false)
        private set
    var loading by mutableStateOf(false)
        private set
    var suggestions by mutableStateOf<Map<Int, List<CscBlockCorrection>>>(emptyMap())
        private set

    fun select(publication: EpubBook?, index: Int) {
        if (publication === book && index == chapter) return
        book = publication
        chapter = index
        refresh()
    }

    fun updateMode(value: String) {
        if (mode == value) return
        mode = value
        prefs.edit().putString(MODE, value).apply()
        refresh()
    }

    fun updateThreshold(value: String) {
        if (threshold == value) return
        threshold = value
        prefs.edit().putString(THRESHOLD, value).apply()
        refresh()
    }

    private fun refresh() {
        checkJob?.cancel()
        suggestions = emptyMap()
        val publication = book ?: return
        if (mode == "none") return
        if (!ready) {
            load(download = false)
            return
        }
        val index = chapter
        val confidence = when (threshold) {
            "conservative" -> 0.95f
            "aggressive" -> 0.80f
            else -> 0.90f
        }
        checkJob = scope.launch {
            try {
                suggestions = withContext(worker) {
                    val source = publication.chapters.checkedChapter(index)
                    checkChapter(index, source) { engine.check(it, confidence) }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                Log.w("ReaderCorrections", "Could not check chapter", failure)
            }
        }
    }

    fun download() = load(download = true)

    private fun load(download: Boolean) {
        if (loading || ready) return
        if (!download && (!CscEngine.isModelAvailable(root) || !CscNativeLoader.isAvailable(context))) return
        loading = true
        loadJob = scope.launch {
            try {
                withContext(worker) {
                    CscNativeLoader.ensureLoaded(context).getOrThrow()
                    if (download) {
                        CscEngine.modelDir(root).mkdirs()
                        downloadFile(CscEngine.MODEL_URL, CscEngine.modelPath(root))
                        downloadFile(CscEngine.VOCAB_URL, CscEngine.vocabPath(root))
                    }
                    ensureActive()
                    engine.load(root).getOrThrow()
                }
                ready = true
                refresh()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                Log.w("ReaderCorrections", "Model unavailable", failure)
                if (download) reportError()
            } finally {
                loading = false
            }
        }
    }

    private suspend fun downloadFile(url: String, destination: File) {
        val connection = URL(url).openConnection() as HttpURLConnection
        val temp = File.createTempFile("csc-", ".part", destination.parentFile)
        try {
            connection.connectTimeout = 30_000
            connection.readTimeout = 60_000
            connection.inputStream.use { input ->
                temp.outputStream().use { output ->
                    val buffer = ByteArray(128 * 1024)
                    while (true) {
                        currentCoroutineContext().ensureActive()
                        val count = input.read(buffer)
                        if (count < 0) break
                        output.write(buffer, 0, count)
                    }
                }
            }
            currentCoroutineContext().ensureActive()
            check(temp.length() > 0 && temp.renameTo(destination)) { "Cannot install correction model" }
        } finally {
            connection.disconnect()
            temp.delete()
        }
    }

    fun close() {
        checkJob?.cancel()
        loadJob?.cancel()
        worker.dispatch(EmptyCoroutineContext) { engine.release() }
    }
}
