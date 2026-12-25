package com.zhongbai233.epub.reader.ui.reader

import com.zhongbai233.epub.reader.model.readerSourceText
import android.graphics.Paint
import android.text.SpannableString
import android.text.Spanned
import android.text.style.LeadingMarginSpan
import com.zhongbai233.epub.reader.model.NativeDimension
import com.zhongbai233.epub.reader.model.ChapterImage
import kotlin.math.roundToInt
import android.os.Build
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import com.zhongbai233.epub.reader.model.ContentBlock
import com.zhongbai233.epub.reader.model.ReaderLocation
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal data class FloatingLayout(
    val width: Int, val height: Int, val paint: TextPaint, val spacing: Float,
    val fallbackSpacing: Boolean, val minimum: Paint.FontMetrics?, val useBounds: Boolean
) {
    // Work off the main thread with a snapshot of the actual TextView's font.
    suspend fun measure(chapter: Int, blocks: List<ContentBlock>, defaultChars: Int,
                        images: List<ChapterImage> = emptyList(), showImages: Boolean = true): List<FloatingLine> {
        val result = mutableListOf<FloatingLine>()
        val context = currentCoroutineContext()
        val media = if (showImages) images.groupBy { it.block } else emptyMap()
        var sequence = 0
        fun picture(index: Int, offset: Int, data: String, alt: String?) {
            val (w, h) = ReaderImageCache.dimensions(data) ?: (width to paint.textSize.toInt())
            val height = (h * minOf(1f, width.toFloat() / w)).roundToInt().coerceAtLeast(1)
            val image = FloatingImage(sequence++, data, alt)
            result.add(FloatingLine(ReaderLocation(chapter, index, offset), offset, "",
                height + spacing.toInt(), image = image))
        }
        for ((index, block) in blocks.withIndex()) {
            context.ensureActive()
            val text = readerSourceText(block)
            val attached = media[index].orEmpty()
            for (image in attached) if (!image.after) picture(index, 0, image.data, image.alt)
            if (showImages && block is ContentBlock.Image) picture(index, 0, block.data, block.alt)
            val redundant = result.isEmpty() && block is ContentBlock.Heading && block.repeatsTitle
            if (text.isBlank() || redundant) {
                for (image in attached) if (image.after) picture(index, text.length, image.data, image.alt)
                continue
            }
            val indent = block.firstIndent(defaultChars)
            val margin = indent?.pixels(paint.textSize, width, paint.density) ?: 0
            val layout = StaticLayout.Builder.obtain(text, 0, text.length, paint, width)
                .apply { if (margin > 0) setIndents(intArrayOf(margin, 0), null) }
                .setIncludePad(false).setBreakStrategy(Layout.BREAK_STRATEGY_SIMPLE)
                .setHyphenationFrequency(Layout.HYPHENATION_FREQUENCY_NONE)
                .apply {
                    // Match TextView when CJK or emoji require a taller fallback font.
                    if (Build.VERSION.SDK_INT >= 28) setUseLineSpacingFromFallbacks(fallbackSpacing)
                    if (Build.VERSION.SDK_INT >= 35) {
                        minimum?.let { setMinimumFontMetrics(it) }
                        setUseBoundsForWidth(useBounds)
                    }
                }.build()
            for (i in 0 until layout.lineCount) {
                val start = layout.getLineStart(i)
                val end = layout.getLineEnd(i)
                if (end <= start) continue
                val row = text.substring(start, end).trimEnd('\n', '\r')
                val pixels = layout.getLineBottom(i) - layout.getLineTop(i) + spacing.toInt()
                result.add(FloatingLine(ReaderLocation(chapter, index, start), end, row, pixels, if (start == 0) indent else null))
            }
            for (image in attached) if (image.after) picture(index, text.length, image.data, image.alt)
        }
        return result
    }
}

// The same first-line margin is used for measurement and TextView rendering.
private fun NativeDimension.pixels(font: Float, width: Int, density: Float): Int =
    (resolve(font / density, width / density) * density)
        .coerceIn(0f, (width - font).coerceAtLeast(0f)).roundToInt()

internal fun FloatingPage.overlayText(layout: FloatingLayout): CharSequence {
    if (firstLines.isEmpty()) return text
    val result = SpannableString(text)
    for ((offset, indent) in firstLines) {
        val end = text.indexOf('\n', offset).let { if (it < 0) text.length else it + 1 }
        val px = indent.pixels(layout.paint.textSize, layout.width, layout.paint.density)
        if (px > 0 && end > offset) result.setSpan(LeadingMarginSpan.Standard(px, 0),
            offset, end, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    return result
}
