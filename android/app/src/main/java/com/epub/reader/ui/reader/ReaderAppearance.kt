package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.runtime.*
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import com.zhongbai233.epub.reader.util.FontItem
import com.zhongbai233.epub.reader.viewmodel.ReaderSettings
import java.io.File

internal class ReaderAppearance(
    val paper: Color, val ink: Color, val link: Color,
    val image: String?, val alpha: Float,
    val fonts: List<FontItem>, val fontFamily: FontFamily, val latin: FontFamily?,
)

@Composable
internal fun rememberReaderAppearance(settings: ReaderSettings): ReaderAppearance {
    val variant = settings.readingAppearance.style.variant(settings.readingDark)
    val targetTextColor = Color(variant.ink)
    val textColor = com.zhongbai233.epub.reader.ui.theme.appearanceColor(targetTextColor, "reader ink")
    val bgColor = com.zhongbai233.epub.reader.ui.theme.appearanceColor(Color(variant.paper), "reader paper")
    val systemFonts = settings.systemFonts
    val fontFamilyName = settings.layout.fontFamily
    val latinFontFamilyName = settings.layout.latinFontFamily
    val linkColor = com.zhongbai233.epub.reader.ui.theme.appearanceColor(
        if (targetTextColor.luminance() < 0.45f) Color(0xFF78B4FF) else Color(0xFF3366CC), "reader links")

    val fontContext = androidx.compose.ui.platform.LocalContext.current
    val availableFonts = remember(systemFonts, com.zhongbai233.epub.reader.util.FontLibrary.revision) {
        (systemFonts + com.zhongbai233.epub.reader.util.FontLibrary.installedFonts(fontContext)).distinctBy { it.displayName }
    }
    val fontFamily: FontFamily =
        remember(fontFamilyName, availableFonts) {
            when (fontFamilyName) {
                "Serif" -> FontFamily.Serif
                "Monospace" -> FontFamily.Monospace
                else -> {
                    val item = availableFonts.find { it.displayName == fontFamilyName }
                    if (item != null) fontFamilyFromFile(item.path) else FontFamily.SansSerif
                }
            }
        }

    val latinFamily = remember(latinFontFamilyName, availableFonts) {
        when (latinFontFamilyName) {
            "" -> null
            "Sans" -> FontFamily.SansSerif
            "Serif" -> FontFamily.Serif
            "Monospace" -> FontFamily.Monospace
            else -> availableFonts.find { it.displayName == latinFontFamilyName }
                ?.let { fontFamilyFromFile(it.path) } ?: FontFamily.SansSerif
        }
    }
    return ReaderAppearance(bgColor, textColor, linkColor, variant.image, variant.strength, availableFonts, fontFamily, latinFamily)
}

/** 从文件路径创建 Compose FontFamily；失败时降级到 SansSerif */
private fun fontFamilyFromFile(path: String): FontFamily =
    try {
        FontFamily(Font(File(path)))
    } catch (_: Exception) {
        FontFamily.SansSerif
    }
