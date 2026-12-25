package com.zhongbai233.epub.reader.viewmodel

import com.zhongbai233.epub.reader.model.*
import org.junit.Assert.*
import org.junit.Test
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

class ReadingProgressTest {
    private val paragraph = ContentBlock.Paragraph(listOf(TextSpan("甲😀乙")))
    private val source = Chapter("Test", listOf(paragraph, paragraph))
    private val entry = BookEntry(title = "Test", uri = "test.epub", lastChapter = 2, lastBlock = 1, lastCharOffset = 2)

    @Test fun resumeConvertsOnlyTheMatchingBlockFromScalarToUtf16() {
        assertEquals(ReaderLocation(2, 1, 3), resumeLocation(entry, 2, source))
        assertEquals(ReaderLocation(0), resumeLocation(entry, 0, source))
        assertEquals(ReaderLocation(2, 1), resumeLocation(entry.copy(lastBlock = 5), 2, source))
        assertEquals(ReaderLocation(2), resumeLocation(entry, 2, Chapter("", emptyList())))
    }

    @Test fun chapterStepsSkipReviewsInBothDirectionsAndStopAtTheEnds() {
        val reviews = setOf(0, 2, 3, 5)
        assertEquals(4, adjacentChapter(1, true, 0..5, reviews))
        assertEquals(1, adjacentChapter(4, false, 0..5, reviews))
        assertNull(adjacentChapter(1, false, 0..5, reviews))
        assertNull(adjacentChapter(4, true, 0..5, reviews))
    }

    @Test fun unresolvedChapterCanBeRetriedWithoutCachingAnEmptyBody() {
        var attempts = 0
        val chapters = LazyChapterList(1) {
            if (++attempts < 3) throw IOException("unavailable")
            source
        }
        assertThrows(IOException::class.java) { chapters.checkedChapter(0) }
        assertTrue(chapters[0].blocks.isEmpty())
        assertEquals(0, chapters.residentCount)
        assertSame(source, chapters.checkedChapter(0))
        assertSame(source, chapters[0])
        assertEquals(3, attempts)
    }

    @Test fun aSlowPrefetchCannotBlockCachedTextOrDecodeTheSameChapterTwice() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val pool = Executors.newFixedThreadPool(2)
        var misses = 0
        val chapters = LazyChapterList(2) { index ->
            if (index == 1) {
                misses++
                started.countDown()
                release.await()
            }
            source
        }
        try {
            assertSame(source, chapters.checked(0))
            val first = pool.submit<Chapter> { chapters.checked(1) }
            assertTrue(started.await(5, TimeUnit.SECONDS))
            val cached = pool.submit<Chapter> { chapters.checked(0) }
            assertSame(source, cached.get(5, TimeUnit.SECONDS))
            val second = pool.submit<Chapter> { chapters.checked(1) }
            release.countDown()
            assertSame(first.get(5, TimeUnit.SECONDS), second.get(5, TimeUnit.SECONDS))
            assertEquals(1, misses)
        } finally {
            release.countDown()
            pool.shutdownNow()
        }
    }
}
