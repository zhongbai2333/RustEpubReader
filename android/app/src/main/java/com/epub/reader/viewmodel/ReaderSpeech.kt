package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.model.EpubBook
import com.zhongbai233.epub.reader.tts.TtsManager

/** Both the reading screen and the floating window control the same narration. */
internal class ReaderSpeech(context: Context, private val prefs: SharedPreferences) {
    private companion object {
        const val VOICE = "tts_voice_name"
        const val RATE = "tts_rate"
        const val VOLUME = "tts_volume"
    }

    val player = TtsManager(context)
    var voice by mutableStateOf(prefs.getString(VOICE, null) ?: player.voiceName)
        private set
    var rate by mutableIntStateOf(prefs.getInt(RATE, 0))
        private set
    var volume by mutableIntStateOf(prefs.getInt(VOLUME, 0))
        private set
    var barVisible by mutableStateOf(false)
        private set

    private var book: EpubBook? = null
    private var chapter = -1

    fun select(publication: EpubBook?, index: Int) {
        if (publication === book && index == chapter) return
        if (publication !== book) barVisible = false
        player.stop()
        book = publication
        chapter = index
    }

    fun updateVoice(value: String) {
        voice = value
        prefs.edit().putString(VOICE, value).apply()
    }

    fun updateRate(value: Int) {
        rate = value
        prefs.edit().putInt(RATE, value).apply()
    }

    fun updateVolume(value: Int) {
        volume = value
        prefs.edit().putInt(VOLUME, value).apply()
    }

    fun play(block: Int = 0, offset: Int = 0) {
        val source = book?.chapters?.getOrNull(chapter) ?: return
        player.voiceName = voice
        player.rate = rate
        player.volume = volume
        barVisible = true
        player.startFrom(source.blocks, block, offset)
    }

    fun closeBar() {
        player.stop()
        barVisible = false
    }

    fun destroy() {
        book = null
        player.destroy()
    }
}
