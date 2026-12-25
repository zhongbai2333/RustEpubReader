package com.zhongbai233.epub.reader.csc

import com.zhongbai233.epub.reader.model.Chapter
import com.zhongbai233.epub.reader.model.CorrectionDto
import com.zhongbai233.epub.reader.model.readerSourceText
import com.zhongbai233.epub.reader.model.unicodeScalarOffset
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

/** Rendering uses UTF-16, while the portable record counts Unicode scalars in this block. */
data class CscBlockCorrection(
    val chapter: Int,
    val blockIndex: Int,
    val localOffset: Int,
    val scalarOffset: Int,
    val original: String,
    val corrected: String,
    val confidence: Float,
    val status: CorrectionStatus = CorrectionStatus.PENDING,
)

internal suspend fun checkChapter(
    index: Int,
    chapter: Chapter,
    infer: (String) -> List<CorrectionInfo>,
): Map<Int, List<CscBlockCorrection>> = buildMap {
    chapter.blocks.forEachIndexed { blockIndex, block ->
        currentCoroutineContext().ensureActive()
        val text = readerSourceText(block)
        if (text.isBlank()) return@forEachIndexed
        val items = infer(text).mapNotNull { item ->
            val offset = item.charOffset
            if (item.original.isEmpty() || !text.startsWith(item.original, offset)) return@mapNotNull null
            CscBlockCorrection(
                index, blockIndex, offset, unicodeScalarOffset(text, offset),
                item.original, item.corrected, item.confidence, item.status,
            )
        }
        if (items.isNotEmpty()) put(blockIndex, items)
    }
}

internal fun reviewedCorrections(
    suggestions: Map<Int, List<CscBlockCorrection>>,
    saved: List<CorrectionDto>,
): Map<Int, List<CscBlockCorrection>> {
    if (suggestions.isEmpty() || saved.isEmpty()) return suggestions
    val records = saved.associateBy { Triple(it.chapter, it.blockIdx, it.charOffset) }
    return suggestions.mapValues { (_, items) ->
        items.map { item ->
            val record = records[Triple(item.chapter, item.blockIndex, item.scalarOffset)]
            if (record?.original != item.original || record.corrected != item.corrected) item
            else item.copy(status = CorrectionStatus.entries.firstOrNull { it.name.equals(record.status, true) } ?: item.status)
        }
    }
}
