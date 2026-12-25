package com.zhongbai233.epub.reader.csc

import com.zhongbai233.epub.reader.model.*
import kotlinx.coroutines.*
import org.junit.Assert.*
import org.junit.Test

class ChapterCorrectionsTest {
    private val chapter = Chapter("", listOf(
        ContentBlock.Paragraph(listOf(TextSpan("首段"))),
        ContentBlock.BlankLine,
        ContentBlock.Paragraph(listOf(TextSpan("甲😀"), TextSpan("错"))),
    ))
    private val suggestion = CorrectionInfo("错", "措", 0.96f, 3, CorrectionStatus.PENDING)

    @Test fun reviewsMatchOnlyTheSameBlockScalarAndReplacement() = runBlocking {
        val found = checkChapter(7, chapter) { listOf(suggestion) }
        val item = found.getValue(2).single()
        assertEquals(setOf(2), found.keys)
        assertEquals(3, item.localOffset)
        assertEquals(2, item.scalarOffset)
        val saved = CorrectionDto(7, 2, 2, "错", "措", "accepted")
        fun reviewed(record: CorrectionDto) = reviewedCorrections(found, listOf(record)).getValue(2).single().status
        assertEquals(CorrectionStatus.ACCEPTED, reviewed(saved))
        for (other in listOf(saved.copy(chapter = 6), saved.copy(blockIdx = 0),
            saved.copy(charOffset = 3), saved.copy(original = "甲"), saved.copy(corrected = "挫"))) {
            assertEquals(CorrectionStatus.PENDING, reviewed(other))
        }
    }

    @Test fun cancellationStopsBeforeTheNextInference() = runBlocking {
        var calls = 0
        val job = launch {
            checkChapter(0, chapter) {
                calls++
                cancel()
                emptyList()
            }
        }
        job.join()
        assertTrue(job.isCancelled)
        assertEquals(1, calls)
    }
}
