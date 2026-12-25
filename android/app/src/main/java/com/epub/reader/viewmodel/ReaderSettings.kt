package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.content.SharedPreferences
import android.content.res.Configuration
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.AppearanceLinkage
import com.zhongbai233.epub.reader.model.ReadingAppearance
import com.zhongbai233.epub.reader.util.FontDiscovery
import com.zhongbai233.epub.reader.util.FontItem
import com.zhongbai233.epub.reader.util.GitHubTokenStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Only these layout values and the paper style are reset by Restore Display. */
internal data class ReadingLayout(
    val fontSize: Float = 18f,
    val fontFamily: String = "Sans",
    val latinFontFamily: String = "",
    val scroll: Boolean = false,
    val pageAnimation: String = "Realistic",
    val forceSingleColumn: Boolean = false,
    val lineSpacing: Float = 1.5f,
    val paraSpacing: Float = 0.5f,
    val textIndent: Int = 2,
    val titleFontScale: Float = 1.5f,
) {
    fun normalized() = copy(
        fontSize = fontSize.coerceIn(12f, 40f),
        lineSpacing = lineSpacing.coerceIn(1f, 3f),
        paraSpacing = paraSpacing.coerceIn(0f, 2f),
        textIndent = textIndent.coerceIn(0, 4),
        titleFontScale = titleFontScale.coerceIn(1f, 2.5f),
    )
}

internal class ReaderSettings(
    context: Context,
    private val prefs: SharedPreferences,
    hasPreviousBook: Boolean,
    reportError: (String) -> Unit,
) {
    private companion object {
        const val INTRODUCTION = "reader.introduction.v1"
        const val LATIN_FONT = "reader.latin_font_family"
        const val FONT_SIZE = "font_size"
        const val DARK_MODE = "dark_mode"
        const val SCROLL_MODE = "scroll_mode"
        const val BG_COLOR_INDEX = "reader_bg_color_index"
        const val CUSTOM_BG_COLOR = "reader_custom_bg_color_argb"
        const val FONT_COLOR_INDEX = "reader_font_color_index"
        const val CUSTOM_FONT_COLOR = "reader_custom_font_color_argb"
        const val FONT_FAMILY = "reader_font_family"
        const val PAGE_ANIMATION = "reader_page_animation"
        const val BG_IMAGE_URI = "reader_bg_image_uri"
        const val BG_IMAGE_ALPHA = "reader_bg_image_alpha"
        const val LANGUAGE = "reader_language"
        const val SHOW_IMMERSIVE_STATUS = "show_immersive_status"
        const val LINE_SPACING = "line_spacing"
        const val FORCE_SINGLE_COLUMN = "force_single_column"
        const val PARA_SPACING = "para_spacing"
        const val TEXT_INDENT = "text_indent"
        const val TITLE_FONT_SCALE = "title_font_scale"
    }

    val translation = LookupService(context, prefs, "translate", reportError)
    val dictionary = LookupService(context, prefs, "dictionary", reportError)
    var layout by mutableStateOf(readLayout())
        private set
    var appearanceLinkage by mutableStateOf(AppearanceLinkage.firstRun())
        private set
    var systemAppearanceDark by mutableStateOf((context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES)
        private set
    var ambientAppearanceDark by mutableStateOf<Boolean?>(null)
        private set
    var ambientSensorAvailable by mutableStateOf(false)
        private set
    val isDarkMode: Boolean get() = appearanceLinkage.appDark(systemAppearanceDark, ambientAppearanceDark)
    val readingDark: Boolean get() = appearanceLinkage.readingDark(systemAppearanceDark, ambientAppearanceDark)
    var readingAppearance by mutableStateOf(ReadingAppearance())
        private set
    var readerLanguage by mutableStateOf("auto")
        private set
    var readerIntroductionSeen by mutableStateOf(false)
        private set
    fun markReaderIntroductionShown() {
        readerIntroductionSeen = true
        prefs.edit().putBoolean(INTRODUCTION, true).apply()
    }
    var showImmersiveStatus by mutableStateOf(true)
        private set
    var systemFonts by mutableStateOf<List<FontItem>>(emptyList())
        private set

    init {
        if (!prefs.contains(INTRODUCTION)) {
            prefs.edit().putBoolean(INTRODUCTION, hasPreviousBook).apply()
        }
        readerIntroductionSeen = prefs.getBoolean(INTRODUCTION, false)
        val hadAppearance = prefs.contains(DARK_MODE) || prefs.contains(ReadingAppearance.storageKey) || prefs.contains(BG_COLOR_INDEX)
        val legacyDark = prefs.getBoolean(DARK_MODE, false)
        readingAppearance = ReadingAppearance.decode(prefs.getString(ReadingAppearance.storageKey, null))
            ?: ReadingAppearance.migrate(
                prefs.getInt(BG_COLOR_INDEX, 0).coerceAtLeast(0),
                prefs.getInt(CUSTOM_BG_COLOR, 0xFFF5F0E8.toInt()),
                prefs.getInt(FONT_COLOR_INDEX, 0).coerceAtLeast(0),
                prefs.getInt(CUSTOM_FONT_COLOR, 0xFF1A1A1A.toInt()),
                prefs.getString(BG_IMAGE_URI, null),
                prefs.getFloat(BG_IMAGE_ALPHA, 0.22f).coerceIn(0f, 1f),
            ).also { prefs.edit().putString(ReadingAppearance.storageKey, it.encoded()).apply() }
        appearanceLinkage = AppearanceLinkage.decode(prefs.getString(AppearanceLinkage.storageKey, null))
            ?: (if (hadAppearance) AppearanceLinkage.migrate(legacyDark, readingAppearance.mode)
                else AppearanceLinkage.firstRun()).also {
                prefs.edit().putString(AppearanceLinkage.storageKey, it.encoded()).apply()
            }
        readerLanguage = I18n.normalize(prefs.getString(LANGUAGE, "auto") ?: "auto")
        showImmersiveStatus = prefs.getBoolean(SHOW_IMMERSIVE_STATUS, true)
        I18n.setLanguage(readerLanguage)
    }

    private fun readLayout(): ReadingLayout {
        val defaults = ReadingLayout()
        return ReadingLayout(
            fontSize = prefs.getFloat(FONT_SIZE, defaults.fontSize),
            fontFamily = prefs.getString(FONT_FAMILY, null) ?: defaults.fontFamily,
            latinFontFamily = prefs.getString(LATIN_FONT, null) ?: defaults.latinFontFamily,
            scroll = prefs.getBoolean(SCROLL_MODE, defaults.scroll),
            pageAnimation = prefs.getString(PAGE_ANIMATION, null) ?: defaults.pageAnimation,
            forceSingleColumn = prefs.getBoolean(FORCE_SINGLE_COLUMN, defaults.forceSingleColumn),
            lineSpacing = prefs.getFloat(LINE_SPACING, defaults.lineSpacing),
            paraSpacing = prefs.getFloat(PARA_SPACING, defaults.paraSpacing),
            textIndent = prefs.getInt(TEXT_INDENT, defaults.textIndent),
            titleFontScale = prefs.getFloat(TITLE_FONT_SCALE, defaults.titleFontScale),
        ).normalized()
    }

    private fun SharedPreferences.Editor.writeLayout(value: ReadingLayout) = apply {
        putFloat(FONT_SIZE, value.fontSize)
        putString(FONT_FAMILY, value.fontFamily)
        putString(LATIN_FONT, value.latinFontFamily)
        putBoolean(SCROLL_MODE, value.scroll)
        putString(PAGE_ANIMATION, value.pageAnimation)
        putBoolean(FORCE_SINGLE_COLUMN, value.forceSingleColumn)
        putFloat(LINE_SPACING, value.lineSpacing)
        putFloat(PARA_SPACING, value.paraSpacing)
        putInt(TEXT_INDENT, value.textIndent)
        putFloat(TITLE_FONT_SCALE, value.titleFontScale)
    }

    fun updateLayout(change: ReadingLayout.() -> ReadingLayout) {
        val next = layout.change().normalized()
        if (next == layout) return
        layout = next
        prefs.edit().writeLayout(next).apply()
    }

    fun resetDisplay() {
        layout = ReadingLayout()
        readingAppearance = ReadingAppearance()
        prefs.edit().writeLayout(layout)
            .putString(ReadingAppearance.storageKey, readingAppearance.encoded())
            .remove(BG_IMAGE_URI).remove(BG_IMAGE_ALPHA)
            .remove(BG_COLOR_INDEX).remove(CUSTOM_BG_COLOR)
            .remove(FONT_COLOR_INDEX).remove(CUSTOM_FONT_COLOR)
            .apply()
    }

    fun discoverFonts(scope: CoroutineScope) {
        scope.launch {
            systemFonts = withContext(Dispatchers.IO) { FontDiscovery.discoverFonts() }
        }
    }

    fun updateAppearanceSignals(system: Boolean, ambient: Boolean?, available: Boolean) {
        systemAppearanceDark = system
        ambientAppearanceDark = ambient
        ambientSensorAvailable = available
    }
    fun updateAppearanceLinkage(value: AppearanceLinkage) {
        appearanceLinkage = value
        prefs.edit().putString(AppearanceLinkage.storageKey, value.encoded()).apply()
    }
    fun toggleReaderDayNight() {
        updateAppearanceLinkage(appearanceLinkage.toggleReading(systemAppearanceDark, ambientAppearanceDark))
    }
    fun updateReadingAppearance(value: ReadingAppearance) {
        readingAppearance = value.normalized()
        prefs.edit().putString(ReadingAppearance.storageKey, readingAppearance.encoded()).apply()
    }

    fun updateLanguage(code: String) {
        readerLanguage = I18n.normalize(code)
        I18n.setLanguage(readerLanguage)
        prefs.edit().putString(LANGUAGE, readerLanguage).apply()
    }

    fun updateShowImmersiveStatus(show: Boolean) {
        showImmersiveStatus = show
        prefs.edit().putBoolean(SHOW_IMMERSIVE_STATUS, showImmersiveStatus).apply()
    }
}

/** Translation and dictionary use independent preferences and encrypted credential slots. */
internal class LookupService(
    private val context: Context,
    private val prefs: SharedPreferences,
    val kind: String,
    private val reportError: (String) -> Unit,
) {
    private val prefix = "${kind}_api_"
    private val slot = "service_$kind"
    private val legacyKey = prefix + "key"

    var url by mutableStateOf(prefs.getString(prefix + "url", "").orEmpty())
        private set
    var model by mutableStateOf(prefs.getString(prefix + "model", null) ?: "gpt-4o-mini")
        private set
    var provider by mutableStateOf(
        prefs.getString(prefix + "provider", null)
            ?: if (url.isEmpty() || url.contains("/chat/completions")) "openai" else "json"
    )
        private set
    var key by mutableStateOf(GitHubTokenStore.load(context, slot).orEmpty())
        private set

    init {
        val legacy = prefs.getString(legacyKey, "").orEmpty()
        if (legacy.isNotEmpty()) {
            if (key.isNotEmpty() || saveKey(legacy)) prefs.edit().remove(legacyKey).apply()
            if (key.isEmpty()) key = legacy
        }
    }

    fun updateUrl(value: String) {
        url = value
        // Preserve an explicit protocol even when the new URL suggests another one.
        prefs.edit().putString(prefix + "url", value).putString(prefix + "provider", provider).apply()
    }

    fun updateModel(value: String) {
        model = value
        prefs.edit().putString(prefix + "model", value).apply()
    }

    fun updateProvider(value: String) {
        provider = value
        prefs.edit().putString(prefix + "provider", value).apply()
    }

    private fun saveKey(value: String): Boolean {
        val result = if (value.isEmpty()) runCatching { GitHubTokenStore.delete(context, slot) }
            else GitHubTokenStore.save(context, value, slot)
        result.exceptionOrNull()?.let { reportError(it.message ?: I18n.t("common.error_unknown")) }
        return result.isSuccess
    }

    fun updateKey(value: String) {
        if (!saveKey(value)) return
        prefs.edit().remove(legacyKey).apply()
        key = value
    }
}
