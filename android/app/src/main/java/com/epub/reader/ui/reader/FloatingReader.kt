package com.zhongbai233.epub.reader.ui.reader

import com.zhongbai233.epub.reader.model.readerSourceText
import android.content.*
import android.net.Uri
import android.provider.Settings
import android.widget.*
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.lifecycle.lifecycleScope
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.EpubBook
import com.zhongbai233.epub.reader.model.NativePresentation
import com.zhongbai233.epub.reader.model.ReaderLocation
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel
import kotlinx.coroutines.*
import kotlin.math.roundToInt

internal enum class FloatingMode(val key: String) {
    MANUAL("floating.manual"), AUTO("floating.auto"), CAPTIONS("floating.captions")
}

@Composable
internal fun rememberFloatingReader(activity: ComponentActivity, vm: ReaderViewModel): FloatingReader {
    val book = vm.currentBook
    val reader = remember(activity, book) { FloatingReader(activity, vm, book) }
    DisposableEffect(reader) {
        var wentToBackground = false
        val lifecycle = androidx.lifecycle.LifecycleEventObserver { _, event ->
            if (event == androidx.lifecycle.Lifecycle.Event.ON_STOP && reader.active) wentToBackground = true
            if (event == androidx.lifecycle.Lifecycle.Event.ON_RESUME && wentToBackground) {
                wentToBackground = false
                if (reader.active) reader.close()
            }
        }
        activity.lifecycle.addObserver(lifecycle)
        onDispose {
            activity.lifecycle.removeObserver(lifecycle)
            reader.close()
        }
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (Settings.canDrawOverlays(activity)) reader.open() else reader.failure()
    }
    if (reader.menu) {
        AlertDialog(onDismissRequest = { reader.menu = false },
            title = { Text(I18n.t("floating.title")) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    FloatingMode.entries.forEach { choice ->
                        TextButton(onClick = { reader.mode = choice }, modifier = Modifier.fillMaxWidth()) {
                            RadioButton(selected = reader.mode == choice, onClick = null)
                            Text(I18n.t(choice.key))
                        }
                    }
                    if (reader.mode != FloatingMode.CAPTIONS) {
                        Text(I18n.t("floating.speed") + "  " + reader.appearance.speed)
                        Slider(reader.appearance.speed.toFloat(), { reader.appearance.speed(it.roundToInt()) }, valueRange = 120f..900f, steps = 12)
                    }
                    FloatingColorSettings(reader.appearance)
                    if (!Settings.canDrawOverlays(activity)) Text(I18n.t("floating.permit"), style = MaterialTheme.typography.bodySmall)
                }
            },
            confirmButton = {
                Button(onClick = {
                    reader.menu = false
                    if (Settings.canDrawOverlays(activity)) reader.open()
                    else runCatching {
                        permission.launch(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:" + activity.packageName)))
                    }.onFailure { reader.failure() }
                }) { Text(I18n.t("floating.overlay")) }
            },
            dismissButton = { TextButton(onClick = { reader.menu = false }) { Text(I18n.t("common.cancel")) } }
        )
    }
    return reader
}

internal class FloatingReader(
    private val activity: ComponentActivity,
    private val vm: ReaderViewModel,
    private val book: EpubBook?,
) {
    val appearance = FloatingAppearance(activity)
    var menu by mutableStateOf(false)
    var mode by mutableStateOf(FloatingMode.MANUAL)
    var active by mutableStateOf(false)
        private set
    var presentation: (Int) -> NativePresentation = { NativePresentation() }
    private var currentPage: FloatingPage? = null
    private var text = ""
    private var styledChapters: NativeChapterList? = null
    private val tts get() = vm.speech.player
    private var pages = emptyList<FloatingPage>()
    private var index = 0
    private var paused = true
    private var session: CoroutineScope? = null
    private var load: Job? = null
    private var timer: Job? = null
    private var panel: FloatingPanel? = null
    private var reflow: Job? = null
    private var anchor: ReaderLocation? = null
    private var measured: MeasuredChapter? = null
    private var narrating = false
    private var previewing = false
    private data class MeasuredChapter(val chapter: Int, val width: Int, val fontSize: Float, val pictures: Boolean, val rows: List<FloatingLine>)
    private fun title(chapter: Int): String =
        book?.chapterTitles?.getOrNull(chapter)?.takeIf { it.isNotBlank() }
            ?: book?.chapters?.getOrNull(chapter)?.title.orEmpty()

    // Take a stable chapter source before dispatch. Closing the overlay can clear
    // the session while a lazy chapter is still being read on a worker thread.
    private fun launchLayout(work: suspend (NativeChapterList, Boolean) -> Unit): Job? {
        val chapters = styledChapters ?: return null
        val pictures = appearance.showImages && !narrating
        return session?.launch {
            try {
                work(chapters, pictures)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                ensureActive()
                android.util.Log.e("FloatingReader", "Page layout failed", error)
                failure()
            }
        }
    }

    private suspend fun measure(
        chapters: NativeChapterList, pictures: Boolean, chapter: Int, layout: FloatingLayout, cached: MeasuredChapter?
    ): MeasuredChapter {
        if (cached != null && cached.pictures == pictures && cached.chapter == chapter && cached.width == layout.width &&
            cached.fontSize == layout.paint.textSize) return cached
        val content = chapters[chapter]
        return MeasuredChapter(chapter, layout.width, layout.paint.textSize, pictures,
            layout.measure(chapter, content.blocks, vm.settings.layout.textIndent,
                content.images, pictures))
    }
    private fun resize(layout: FloatingLayout) {
        if (!active || previewing || load?.isActive == true) return
        val chapter = pages.getOrNull(index)?.start?.chapter ?: return
        val previous = measured
        val picture = currentPage?.images?.firstOrNull()?.image?.id
        reflow?.cancel()
        reflow = launchLayout { chapters, pictures ->
            val current = if (narrating && tts.playing.value)
                ReaderLocation(chapter, tts.currentBlock.value, tts.playbackOffset)
            else anchor ?: pages[index].start
            val (cache, result) = withContext(Dispatchers.Default) {
                val data = measure(chapters, pictures, chapter, layout, previous)
                data to data.rows.screens(layout.height, current)
            }
            if (chapter != pages.getOrNull(index)?.start?.chapter || book !== vm.currentBook) return@launchLayout
            measured = cache
            // Turning off images on a picture-only page must clear the old bitmap.
            pages = result.ifEmpty { listOf(FloatingPage(current, I18n.t("floating.empty"), current.charOffset)) }
            index = pages.atPosition(current.block, current.charOffset, picture).takeIf { it >= 0 } ?: pages.lastIndex
            display(commit = false)
        }
    }
    fun failure(key: String = "floating.unavailable") {
        close()
        Toast.makeText(activity, I18n.t(key), Toast.LENGTH_LONG).show()
    }

    fun open() {
        if (session != null || book == null || book !== vm.currentBook) return
        styledChapters = NativeChapterList(book.chapters, emptyMap(), presentation)
        session = CoroutineScope(SupervisorJob(activity.lifecycleScope.coroutineContext.job) + Dispatchers.Main)
        paused = mode == FloatingMode.MANUAL
        narrating = mode == FloatingMode.CAPTIONS
        panel = FloatingPanel(activity, appearance, narrating, ::speechAction, { tts.playbackGain = it },
            ::resize, { act(it) }, ::close, { failure() }, { showing ->
                previewing = showing
                if (showing) { timer?.cancel(); reflow?.cancel() } else schedule()
            }) {
            if (!narrating) schedule()
        }
        val following = mode == FloatingMode.CAPTIONS && tts.playingFrom(book.chapters[vm.currentChapter].blocks)
        if (following) paused = tts.paused.value
        val point = if (following) ReaderLocation(vm.currentChapter, tts.currentBlock.value, tts.playbackOffset)
            else ReaderLocation(vm.currentChapter, vm.currentBlock, vm.currentCharOffset)
        anchor = point
        loadChapter(point.chapter, 1, point) {
            try {
                active = true
                panel?.show()
                activity.moveTaskToBack(true)
                if (mode != FloatingMode.CAPTIONS) tts.stop()
                display(startSpeech = !following, commit = following)
            } catch (_: Exception) { failure() }
        }
    }

    private fun loadChapter(chapter: Int, step: Int, point: ReaderLocation? = null, ready: () -> Unit) {
        val source = book ?: return
        timer?.cancel()
        load?.cancel()
        reflow?.cancel()
        val layout = panel?.measurement() ?: return
        val cached = measured
        load = launchLayout { chapters, pictures ->
            val result = withContext(Dispatchers.IO) {
                var ch = chapter
                while (ch in source.chapters.indices) {
                    ensureActive()
                    if (ch in vm.reviewChapterIndices) { ch += step; continue }
                    val data = measure(chapters, pictures, ch, layout, cached)
                    val list = data.rows.screens(layout.height)
                    val idx = when {
                        point?.chapter == ch -> list.atPosition(point.block, point.charOffset)
                        step < 0 -> list.lastIndex
                        else -> 0
                    }
                    if (idx in list.indices) return@withContext Triple(list, idx, data)
                    ch += step
                }
                null
            }
            load = null
            if (source !== vm.currentBook) { close(); return@launchLayout }
            if (result == null) {
                if (!active) failure("floating.empty")
                else {
                    paused = !narrating || !tts.playing.value || tts.paused.value
                    if (narrating && measured?.pictures == true && !tts.playing.value) {
                        narrating = false
                        Toast.makeText(activity, I18n.t("floating.empty"), Toast.LENGTH_SHORT).show()
                    }
                    updateControls()
                    schedule()
                }
                return@launchLayout
            }
            pages = result.first
            index = result.second
            measured = result.third
            ready()
            // A resize can finish while a different chapter is loading.
            val latest = panel?.measurement()
            if (latest != null && (layout.width != latest.width ||
                layout.height != latest.height || layout.paint.textSize != latest.paint.textSize)) {
                resize(latest)
            }
        }
    }

    private fun display(startSpeech: Boolean = false, commit: Boolean = true, afterManualTurn: Boolean = false) {
        val page = pages.getOrNull(index) ?: return
        if (book == null || book !== vm.currentBook) { close(); return }
        currentPage = page
        text = page.text
        if (commit || page.start.chapter != vm.currentChapter) {
            anchor = page.start
            vm.commitFloatingPosition(book, page.start)
        }
        vm.activityTracker.touch()
        if (narrating && startSpeech) {
            val resume = !commit && vm.currentBlock in page.start.block..page.endBlock
            if (resume) vm.speech.play(vm.currentBlock, vm.currentCharOffset)
            else vm.speech.play(page.start.block, page.start.charOffset)
            if (paused) tts.pause()
        }
        updateControls()
        schedule(afterManualTurn)
    }

    private fun schedule(afterManualTurn: Boolean = false) {
        timer?.cancel()
        if (paused || previewing || load?.isActive == true) return
        val parent = session ?: return
        timer = parent.launch {
            if (narrating) {
                while (isActive) {
                    delay(300)
                    if (!tts.playing.value) {
                        if (tts.chapterFinished) {
                            loadChapter(pages[index].start.chapter + 1, 1) { display(startSpeech = true) }
                        } else {
                            paused = true
                            currentPage = null
                            text = tts.status.value
                            updateControls()
                        }
                        break
                    }
                    val next = pages.atPosition(tts.currentBlock.value, tts.playbackOffset)
                    if (next in pages.indices && next != index) {
                        reflow?.cancel()
                        index = next
                        display()
                        break
                    }
                }
            } else {
                val page = currentPage ?: return@launch
                val wait = page.delayMs(appearance.speed, appearance.imageSeconds, afterManualTurn)
                if (wait <= 0) { failure(); return@launch }
                delay(wait)
                act(1, manual = false)
            }
        }
    }

    private fun speechAction(action: SpeechAction) {
        val page = pages.getOrNull(index) ?: return
        if (!active || book == null || vm.currentBook !== book) return
        reflow?.cancel()
        when (action) {
            SpeechAction.STOP -> {
                if (!narrating) return
                timer?.cancel()
                load?.cancel()
                tts.stop()
                narrating = false
                paused = true
                panel?.let { resize(it.measurement()) }
            }
            SpeechAction.TOGGLE -> {
                if (!narrating || !tts.playing.value) {
                    narrating = true
                    paused = false
                    val point = anchor ?: page.start
                    loadChapter(point.chapter, 1, point) { display(startSpeech = true, commit = false) }
                } else act(0)
            }
            SpeechAction.NEXT, SpeechAction.PREVIOUS -> {
                if (!narrating) return
                val step = if (action == SpeechAction.NEXT) 1 else -1
                val chapter = page.start.chapter
                val blocks = book.chapters[chapter].blocks
                var target = tts.currentBlock.value.takeIf { it >= 0 } ?: page.start.block
                do { target += step } while (target in blocks.indices && readerSourceText(blocks[target]).isBlank())
                fun seek(point: ReaderLocation) {
                    index = pages.atPosition(point.block, 0).coerceAtLeast(0)
                    anchor = point
                    vm.commitFloatingPosition(book, point)
                    display(startSpeech = true, commit = false)
                }
                timer?.cancel()
                load?.cancel()
                if (target in blocks.indices) seek(ReaderLocation(chapter, target))
                else loadChapter(chapter + step, step) {
                    val destination = pages[index]
                    seek(ReaderLocation(destination.start.chapter, if (step > 0) destination.start.block else destination.endBlock))
                }
            }
        }
    }

    private fun act(direction: Int, manual: Boolean = true) {
        if (!active || direction !in -1..1) return
        reflow?.cancel()
        timer?.cancel()
        load?.cancel()
        if (direction == 0) {
            paused = !paused
            if (narrating) {
                if (!tts.playing.value) { display(startSpeech = true); return }
                if (paused) tts.pause() else tts.resume()
            }
            updateControls()
            schedule()
        } else if (index + direction in pages.indices) {
            index += direction
            display(startSpeech = true, afterManualTurn = manual)
        } else {
            loadChapter(pages[index].start.chapter + direction, direction) {
                display(startSpeech = true, afterManualTurn = manual)
            }
        }
    }

    private fun updateControls() {
        val chapter = pages.getOrNull(index)?.start?.chapter ?: return
        val fraction = (index + 1f) / pages.size
        panel?.let { window ->
            val header = title(chapter).ifBlank { book?.title.orEmpty() }
            window.update(chapter, header, "${index + 1} / ${pages.size}", currentPage, text, fraction, paused, narrating)
        }
    }

    fun close() {
        session?.cancel()
        session = null
        timer = null
        load = null
        runCatching { panel?.dismiss() }
        if (panel != null) tts.playbackGain = 1f
        panel = null
        measured = null
        reflow = null
        anchor = null
        if (active && narrating && vm.currentBook === book) tts.stop()
        previewing = false
        active = false
        pages = emptyList()
        currentPage = null
        styledChapters = null
    }

}
