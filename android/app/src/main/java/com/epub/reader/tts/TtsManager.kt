package com.zhongbai233.epub.reader.tts

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.util.Log
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.ContentBlock
import com.zhongbai233.epub.reader.model.readerSourceText
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.io.File

internal interface SpeechEngine {
    /** Returns null on synthesis failure. Cancellation must propagate to the caller. */
    suspend fun synthesize(text: String, voice: String, rate: Int, volume: Int): ByteArray?
    fun shutdown()
}

/**
 * TTS playback manager — handles block-by-block synthesis and playback
 * with prefetch for gapless audio.
 */
internal class TtsManager(
    context: Context,
    private val engine: SpeechEngine = EdgeTtsEngine(),
) {

    companion object {
        private const val TAG = "TtsManager"
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val cacheDir = File(context.cacheDir, "tts_audio").also { it.mkdirs() }

    // ── Public state ──
    private val _playing = MutableStateFlow(false)
    val playing: StateFlow<Boolean> = _playing.asStateFlow()

    private val _paused = MutableStateFlow(false)
    val paused: StateFlow<Boolean> = _paused.asStateFlow()

    private val _currentBlock = MutableStateFlow(-1)
    val currentBlock: StateFlow<Int> = _currentBlock.asStateFlow()

    private val _status = MutableStateFlow("")
    val status: StateFlow<String> = _status.asStateFlow()

    // ── Configuration ──
    var voiceName: String = "zh-CN-XiaoxiaoNeural"
    var rate: Int = 0
    var volume: Int = 0
    // Playback gain is independent of the synthesis volume and system volume.
    var playbackGain = 1f
        set(value) {
            field = value.coerceIn(0f, 1f)
            mediaPlayer?.setVolume(field, field)
        }

    // ── Internal state ──
    private var blocks: List<ContentBlock> = emptyList()
    private var mediaPlayer: MediaPlayer? = null
    val audible: Boolean get() = runCatching { mediaPlayer?.isPlaying == true }.getOrDefault(false)
    private var prefetchJob: Job? = null
    private var prefetchBlock: Int = -1
    private var prefetchBytes: ByteArray? = null
    private var synthesisJob: Job? = null
    private var currentTempFile: File? = null

    fun start(chapterBlocks: List<ContentBlock>) = startFrom(chapterBlocks, 0)

    // Edge playback here has no word marks. Use the elapsed fraction of the
    // current clip only to choose a page; never persist this interpolated index.
    fun playingFrom(source: List<ContentBlock>) = playing.value && source === blocks
    var chapterFinished = false
        private set
    private var initialOffset = 0
    val playbackOffset: Int get() {
        val length = blockText(_currentBlock.value).length
        val fraction = runCatching {
            mediaPlayer?.let { it.currentPosition.toDouble() / it.duration.coerceAtLeast(1) }
        }.getOrNull() ?: 0.0
        return initialOffset + ((length - initialOffset).coerceAtLeast(0) * fraction.coerceIn(0.0, 0.999999)).toInt()
    }

    fun startFrom(chapterBlocks: List<ContentBlock>, blockIndex: Int, offset: Int = 0) {
        stop()
        blocks = chapterBlocks
        val target = nextReadableBlock(blockIndex.coerceAtLeast(0))
        if (target >= blocks.size) {
            finish("tts.book_done", completed = true)
            return
        }
        _playing.value = true
        _paused.value = false
        if (target == blockIndex) {
            val text = blockText(target)
            initialOffset = offset.coerceIn(0, text.length)
            if (initialOffset in 1 until text.length && text[initialOffset].isLowSurrogate()) initialOffset--
        }
        _currentBlock.value = target
        synthesizeAndPlay(target)
    }

    fun pause() {
        if (!_playing.value || _paused.value) return
        mediaPlayer?.pause()
        _paused.value = true
    }

    fun resume() {
        if (!_playing.value || !_paused.value) return
        mediaPlayer?.start()
        _paused.value = false
    }

    fun togglePause() {
        if (_paused.value) resume() else pause()
    }

    fun stop() {
        chapterFinished = false
        initialOffset = 0
        synthesisJob?.cancel()
        prefetchJob?.cancel()
        synthesisJob = null
        prefetchJob = null
        blocks = emptyList()
        releasePlayer()
        prefetchBytes = null
        prefetchBlock = -1
        _playing.value = false
        _paused.value = false
        _currentBlock.value = -1
        _status.value = ""
    }

    private fun finish(message: String, completed: Boolean = false) {
        stop()
        chapterFinished = completed
        _status.value = I18n.t(message)
    }

    private fun releasePlayer() {
        mediaPlayer?.run {
            setOnCompletionListener(null)
            setOnErrorListener(null)
            release()
        }
        mediaPlayer = null
        currentTempFile?.delete()
        currentTempFile = null
    }

    fun destroy() {
        stop()
        scope.cancel()
        engine.shutdown()
    }

    // ── Internal logic ──

    private fun synthesizeAndPlay(blockIdx: Int) {
        val text = blockText(blockIdx).drop(initialOffset)
        if (text.isBlank()) {
            advanceToNext()
            return
        }

        _status.value = I18n.t("tts.synthesizing_label")
        synthesisJob?.cancel()
        synthesisJob = scope.launch {
            val bytes = engine.synthesize(text, voiceName, rate, volume)
            if (!isActive) return@launch

            if (bytes != null) {
                _status.value = ""
                if (playBytes(bytes)) startPrefetch(blockIdx)
            } else {
                finish("tts.error_synthesis_failed")
            }
        }
    }

    private fun startPrefetch(currentIdx: Int) {
        val next = nextReadableBlock(currentIdx + 1)
        if (next >= blocks.size) {
            prefetchBytes = null
            prefetchBlock = -1
            return
        }
        val text = blockText(next)

        prefetchBlock = next
        prefetchBytes = null
        prefetchJob?.cancel()
        prefetchJob = scope.launch {
            val bytes = engine.synthesize(text, voiceName, rate, volume)
            if (isActive && bytes != null) {
                prefetchBytes = bytes
            }
        }
    }

    private fun advanceToNext() {
        val next = nextReadableBlock(_currentBlock.value + 1)
        if (next >= blocks.size) {
            finish("tts.chapter_done", completed = true)
            return
        }
        initialOffset = 0
        releasePlayer()
        _currentBlock.value = next

        // Check if prefetch is ready
        if (prefetchBlock == next && prefetchBytes != null) {
            val bytes = prefetchBytes!!
            prefetchBytes = null
            _status.value = ""
            if (playBytes(bytes)) startPrefetch(next)
        } else {
            synthesizeAndPlay(next)
        }
    }

    private fun playBytes(bytes: ByteArray): Boolean {
        releasePlayer()
        return try {
            val tempFile = File.createTempFile("clip-", ".mp3", cacheDir)
            currentTempFile = tempFile
            tempFile.writeBytes(bytes)
            val player = MediaPlayer()
            mediaPlayer = player
            player.setAudioAttributes(
                AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                    .setUsage(AudioAttributes.USAGE_MEDIA).build()
            )
            player.setDataSource(tempFile.absolutePath)
            player.prepare()
            player.setOnCompletionListener { completed ->
                if (completed === mediaPlayer) advanceToNext()
            }
            player.setOnErrorListener { failed, what, extra ->
                if (failed === mediaPlayer) {
                    Log.e(TAG, "MediaPlayer error: what=$what extra=$extra")
                    finish("tts.error_playback")
                }
                true
            }
            player.setVolume(playbackGain, playbackGain)
            if (!_paused.value) player.start()
            true
        } catch (failure: Exception) {
            Log.e(TAG, "Playback failed", failure)
            finish("tts.error_playback")
            false
        }
    }

    private fun nextReadableBlock(from: Int): Int {
        var index = from
        while (index < blocks.size && blockText(index).isBlank()) index++
        return index
    }

    private fun blockText(index: Int) = readerSourceText(blocks.getOrNull(index))
}
