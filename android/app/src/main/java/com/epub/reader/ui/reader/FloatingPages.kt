package com.zhongbai233.epub.reader.ui.reader

import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.model.ContentBlock
import com.zhongbai233.epub.reader.model.ReaderLocation
import com.zhongbai233.epub.reader.model.NativeDimension


// Offsets here index the displayed text. No padding characters enter book coordinates.
internal data class FloatingImage(val id: Int, val data: String, val alt: String?)
internal data class PageImage(val offset: Int, val image: FloatingImage, val height: Int)
internal data class FirstLine(val offset: Int, val indent: NativeDimension)
internal data class FloatingPage(
    val start: ReaderLocation, val text: String, val end: Int,
    val endBlock: Int = start.block, val firstLines: List<FirstLine> = emptyList(),
    val images: List<PageImage> = emptyList()
) {
    fun delayMs(speed: Int, imageSeconds: Int, afterManualTurn: Boolean): Long =
        RustBridge.floatingDelayMs(text, speed, if (images.isEmpty()) 0 else imageSeconds, afterManualTurn)
}

internal fun ContentBlock.firstIndent(defaultChars: Int): NativeDimension? {
    if (this !is ContentBlock.Paragraph) return null
    return nativeStyle.indentLength ?: NativeDimension(em = nativeStyle.indent ?: defaultChars.toFloat())
}

internal fun List<FloatingPage>.atPosition(block: Int, offset: Int, picture: Int? = null): Int {
    if (picture != null) {
        val page = indexOfFirst { screen -> screen.images.any { it.image.id == picture } }
        if (page >= 0) return page
    }
    return indexOfFirst { it.endBlock > block || it.endBlock == block &&
        (it.end > offset || it.end == offset && it.images.lastOrNull()?.offset == it.text.lastIndex) }
}

// A measured line has two independent lengths: the UTF-16 span in the book
// and the pixels it occupies in the overlay. Neither depends on window height.
internal data class FloatingLine(val start: ReaderLocation, val end: Int, val text: String, val height: Int, val indent: NativeDimension? = null, val image: FloatingImage? = null)

internal fun List<FloatingLine>.screens(height: Int, anchor: ReaderLocation? = null): List<FloatingPage> {
    require(height > 0)
    val pages = mutableListOf<FloatingPage>()
    val content = StringBuilder()
    val firstLines = mutableListOf<FirstLine>()
    val images = mutableListOf<PageImage>()
    var first = 0
    var used = 0
    fun finish(last: Int) {
        val tail = this[last]
        pages.add(FloatingPage(this[first].start, content.toString(), tail.end, tail.start.block, firstLines.toList(), images.toList()))
        images.clear()
        firstLines.clear()
        content.clear()
        used = 0
        first = last + 1
    }
    forEachIndexed { index, line ->
        val start = line.start
        // Keep the line under the reader's eye at the top across resizes.
        val anchored = anchor != null && start.block == anchor.block &&
            anchor.charOffset in start.charOffset until line.end
        val picture = line.image
        val standalone = picture != null && line.height > height / 2
        val pixels = if (standalone) height else line.height
        if (index > first && (used + pixels > height || anchored)) finish(index - 1)
        if (index > first) content.append('\n')
        if (start.charOffset == 0) line.indent?.let { firstLines.add(FirstLine(content.length, it)) }
        if (picture != null) {
            images.add(PageImage(content.length, picture, pixels))
            content.append('\uFFFC')
        } else content.append(line.text)
        used += pixels
    }
    if (first < size) finish(lastIndex)
    return pages
}
