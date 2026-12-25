package com.zhongbai233.epub.reader.ui.reader

import com.zhongbai233.epub.reader.model.ContentBlock
import com.zhongbai233.epub.reader.model.TextSpan
import com.zhongbai233.epub.reader.model.NativeStyle
import com.zhongbai233.epub.reader.model.NativeDimension
import com.zhongbai233.epub.reader.model.ReaderLocation
import org.junit.Assert.*
import org.junit.Test

class FloatingPagesTest {
    @Test fun measuredRowsReflowWithoutChangingTheSourcePosition() {
        val rows = (0 until 15).map { i ->
            FloatingLine(ReaderLocation(2, i / 5, (i % 5) * 6), (i % 5 + 1) * 6, "row$i", 20)
        }
        val anchor = rows[6].start.copy(charOffset = 9)
        for ((height, count) in listOf(60 to 3, 121 to 6, 39 to 1, 200 to 9)) {
            val pages = rows.screens(height, anchor)
            val selected = pages[pages.atPosition(anchor.block, anchor.charOffset)]
            assertEquals(rows[6].start, selected.start)
            assertEquals(count, selected.text.lines().size)
            assertEquals(rows.map { it.text }, pages.flatMap { it.text.lines() })
            assertEquals(rows.last().end, pages.last().end)
        }
    }

    @Test fun firstLinesRespectPublisherZeroAndFallback() {
        fun paragraph(style: NativeStyle) = ContentBlock.Paragraph(listOf(TextSpan("ab😀")), nativeStyle = style)
        val indent = NativeDimension(em = 1.5f)
        assertEquals(indent, paragraph(NativeStyle(indentLength = indent)).firstIndent(2))
        assertEquals(NativeDimension(), paragraph(NativeStyle(indent = 0f)).firstIndent(2))
        assertEquals(NativeDimension(em = 3f), paragraph(NativeStyle()).firstIndent(3))
        assertNull(ContentBlock.Heading(2, listOf(TextSpan("Heading"))).firstIndent(3))
    }

    @Test fun resizingKeepsMarginsOnlyOnParagraphStarts() {
        val indent = NativeDimension(percent = 0.1f)
        val rows = listOf(
            FloatingLine(ReaderLocation(1, 0, 0), 3, "abc", 10, indent),
            FloatingLine(ReaderLocation(1, 0, 3), 6, "def", 10),
            FloatingLine(ReaderLocation(1, 1, 0), 3, "ghi", 10, indent)
        )
        assertEquals(listOf(FirstLine(0, indent), FirstLine(8, indent)), rows.screens(30).single().firstLines)
        val pages = rows.screens(20, rows[1].start)
        assertEquals(rows[1].start, pages[1].start)
        assertEquals(listOf(FirstLine(4, indent)), pages[1].firstLines)
    }

    @Test fun consecutivePicturesKeepTheirIdentityOnSharedAnchors() {
        val start = ReaderLocation(0, 0)
        fun image(id: Int, height: Int) = FloatingLine(start, 0, "", height,
            image = FloatingImage(id, "picture", null))
        val rows = listOf(image(0, 200), image(1, 150), image(2, 15), FloatingLine(start, 4, "body", 20))
        val pages = rows.screens(100)
        assertEquals(3, pages.size)
        assertEquals(listOf(0, 1, 2), pages.flatMap { page -> page.images.map { it.image.id } })
        assertEquals(0, pages.atPosition(0, 0))
        assertEquals(1, pages.atPosition(0, 0, 1))
        assertEquals(2, pages.atPosition(0, 1))
        assertTrue(pages.last().text.endsWith("body"))
        assertEquals(4, pages.last().end)
        assertEquals(4, rows.screens(30).size)
        assertEquals(2, rows.take(2).screens(100).size)
        val continuation = FloatingLine(start.copy(charOffset = 4), 8, "more", 20)
        val mixed = (rows.takeLast(2) + continuation).screens(40)
        assertEquals(1, mixed.atPosition(0, 4))
    }
}
