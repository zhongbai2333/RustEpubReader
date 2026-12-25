package com.zhongbai233.epub.reader.ui.reader

import com.zhongbai233.epub.reader.model.utf16TextOffset
import com.zhongbai233.epub.reader.model.HighlightDto

internal data class HighlightTextRange(val start: Int, val end: Int)

/** Intersect one source highlight with a painted fragment; end is exclusive. */
internal fun highlightFragmentRange(
    highlight: HighlightDto, chapter: Int, block: Int, source: String,
    fragmentStart: Int, fragmentLength: Int,
): HighlightTextRange? {
    if (highlight.chapter != chapter || block !in highlight.startBlock..highlight.endBlock || fragmentStart < 0 || fragmentLength <= 0) return null
    val start = if (block == highlight.startBlock) utf16TextOffset(source, highlight.startOffset) else 0
    val end = if (block == highlight.endBlock) utf16TextOffset(source, highlight.endOffset) else source.length
    val fragmentEnd = (fragmentStart.toLong() + fragmentLength).coerceAtMost(source.length.toLong()).toInt()
    val left = maxOf(start, fragmentStart)
    val right = minOf(end, fragmentEnd)
    return if (left < right) HighlightTextRange(left - fragmentStart, right - fragmentStart) else null
}
