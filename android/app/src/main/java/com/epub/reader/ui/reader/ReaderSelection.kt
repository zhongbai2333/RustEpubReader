package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.runtime.*
import androidx.compose.ui.focus.FocusManager
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInWindow

/** Shared by scrolling and paginated content. Offsets refer to the original block. */
internal class ReaderSelection(private val focusManager: FocusManager) {
    var textSelection by mutableStateOf<TextSelectionState?>(null)
    private var selectionAnchorRange: TextSelectionState? = null
    var draggingHandle by mutableStateOf<Int?>(null)
    var rootLayoutCoords by mutableStateOf<LayoutCoordinates?>(null)
    val blockLayoutRegistry = mutableMapOf<Int, BlockLayoutInfo>()
    var selectionMenuVisible by mutableStateOf(false)
        private set
    var selectionRect by mutableStateOf(androidx.compose.ui.geometry.Rect.Zero)
    var selectionCopyCallback: (() -> Unit)? = null
        private set
    val customTextToolbar = CustomTextToolbar(
        onShowMenu = { rect, onCopy ->
            selectionRect = rect
            selectionCopyCallback = onCopy
            selectionMenuVisible = true
        },
        onHideMenu = {
            selectionMenuVisible = false
            selectionCopyCallback = null
        },
    )

    fun hideSelectionMenu() {
        selectionMenuVisible = false
        selectionRect = androidx.compose.ui.geometry.Rect.Zero
        selectionCopyCallback = null
        if (customTextToolbar.status == androidx.compose.ui.platform.TextToolbarStatus.Shown) {
            customTextToolbar.hide()
        }
    }

    fun clearSelectionUi() {
        focusManager.clearFocus(true)
        textSelection = null
        selectionAnchorRange = null
        draggingHandle = null
        hideSelectionMenu()
    }

    private fun compareSelectionPositions(
        blockA: Int,
        charA: Int,
        blockB: Int,
        charB: Int,
    ): Int =
        when {
            blockA != blockB -> blockA.compareTo(blockB)
            else -> charA.compareTo(charB)
        }

    private fun findNearestSelectionTarget(rawOffset: Offset): Pair<Int, Int>? {
        val root = rootLayoutCoords ?: return null
        var minBlock = -1
        var minOffset = -1
        var minDistance = Float.MAX_VALUE

        for ((idx, info) in blockLayoutRegistry.entries.toList()) {
            if (!info.coordinates.isAttached) continue
            if (info.text.isBlank()) continue
            try {
                val childOffset = info.coordinates.localPositionOf(root, rawOffset)
                val clampedX = childOffset.x.coerceIn(0f, info.coordinates.size.width.toFloat())
                val clampedY = childOffset.y.coerceIn(0f, info.coordinates.size.height.toFloat())
                val dx = childOffset.x - clampedX
                val dy = childOffset.y - clampedY
                val dist = dx * dx + dy * dy

                if (dist < minDistance) {
                    minDistance = dist
                    minBlock = idx
                    minOffset =
                        info.sourceCharOffset +
                            info.layoutResult.getOffsetForPosition(Offset(clampedX, clampedY))
                }
            } catch (_: Exception) {}
        }

        return if (minBlock != -1 && minDistance <= 500000f) {
            minBlock to minOffset
        } else {
            null
        }
    }

    private fun expandSelectionToWord(blockIndex: Int, charOffset: Int): TextSelectionState {
        var actualBlock = blockIndex
        var actualOffset = charOffset
        val info = blockLayoutRegistry[actualBlock]

        // If the block has blank text, find the nearest non-blank block
        if (info == null || info.text.isBlank()) {
            val candidates =
                blockLayoutRegistry.entries
                    .filter { it.value.text.isNotBlank() }
                    .sortedBy { kotlin.math.abs(it.key - blockIndex) }
            val nearest = candidates.firstOrNull()
            if (nearest != null) {
                actualBlock = nearest.key
                actualOffset =
                    nearest.value.sourceCharOffset +
                        if (nearest.key < blockIndex) nearest.value.text.length else 0
            } else {
                return TextSelectionState(blockIndex, 0, blockIndex, 0)
            }
        }

        val actualInfo = blockLayoutRegistry[actualBlock]
        var wordStart = actualOffset
        var wordEnd = actualOffset

        if (actualInfo != null) {
            val len = actualInfo.text.length
            val safeOffset =
                (actualOffset - actualInfo.sourceCharOffset).coerceIn(
                    0,
                    if (len > 0) len - 1 else 0,
                )
            try {
                val wordBoundary = actualInfo.layoutResult.getWordBoundary(safeOffset)
                wordStart = wordBoundary.start + actualInfo.sourceCharOffset
                wordEnd = wordBoundary.end + actualInfo.sourceCharOffset
            } catch (_: Exception) {}
            if (wordStart >= wordEnd) {
                wordStart = safeOffset + actualInfo.sourceCharOffset
                wordEnd = (safeOffset + 1).coerceAtMost(len) + actualInfo.sourceCharOffset
            }
        }

        return TextSelectionState(actualBlock, wordStart, actualBlock, wordEnd)
    }

    fun getSelectedText(sel: TextSelectionState): String {
        val sb = StringBuilder()
        for (blockIdx in sel.startBlock..sel.endBlock) {
            val info = blockLayoutRegistry[blockIdx] ?: continue
            val text = info.text
            val start =
                if (blockIdx == sel.startBlock) {
                    (sel.startChar - info.sourceCharOffset).coerceIn(0, text.length)
                } else 0
            val end =
                if (blockIdx == sel.endBlock) {
                    (sel.endChar - info.sourceCharOffset).coerceIn(0, text.length)
                } else text.length
            if (start < end) {
                if (sb.isNotEmpty()) sb.append("\n")
                sb.append(text.substring(start, end))
            }
        }
        return sb.toString()
    }

    fun updateSelectionMenuFromCurrentSelection() {
        val sel = textSelection
        if (sel == null) {
            selectionRect = androidx.compose.ui.geometry.Rect.Zero
            hideSelectionMenu()
            return
        }

        var topY = Float.MAX_VALUE
        var rightX = 0f
        for ((idx, info) in blockLayoutRegistry.entries.toList()) {
            if (idx !in sel.startBlock..sel.endBlock || !info.coordinates.isAttached) continue
            try {
                val bounds = info.coordinates.boundsInWindow()
                if (bounds.top < topY) topY = bounds.top
                if (bounds.right > rightX) rightX = bounds.right
            } catch (_: Exception) {}
        }

        if (topY != Float.MAX_VALUE) {
            selectionRect =
                androidx.compose.ui.geometry.Rect(rightX - 300f, topY - 150f, rightX, topY)
        } else {
            selectionRect = androidx.compose.ui.geometry.Rect.Zero
        }
        selectionMenuVisible = true
    }

    fun getSelectionHandlePositions(): Pair<Offset, Offset>? {
        val sel = textSelection ?: return null
        val root = rootLayoutCoords ?: return null
        val startInfo = blockLayoutRegistry[sel.startBlock] ?: return null
        val endInfo = blockLayoutRegistry[sel.endBlock] ?: return null
        if (!startInfo.coordinates.isAttached || !endInfo.coordinates.isAttached) return null
        if (startInfo.text.isEmpty() || endInfo.text.isEmpty()) return null

        return try {
            val startIndex =
                (sel.startChar - startInfo.sourceCharOffset).coerceIn(
                    0,
                    (startInfo.text.length - 1).coerceAtLeast(0),
                )
            val endIndex =
                (sel.endChar - endInfo.sourceCharOffset - 1).coerceIn(
                    0,
                    (endInfo.text.length - 1).coerceAtLeast(0),
                )
            val startBox = startInfo.layoutResult.getBoundingBox(startIndex)
            val endBox = endInfo.layoutResult.getBoundingBox(endIndex)
            val startHandle =
                root.localPositionOf(startInfo.coordinates, Offset(startBox.left, startBox.bottom))
            val endHandle =
                root.localPositionOf(endInfo.coordinates, Offset(endBox.right, endBox.top))
            startHandle to endHandle
        } catch (_: Exception) {
            null
        }
    }

    fun updateSelectionFromHandle(handle: Int, rawOffset: Offset) {
        val sel = textSelection ?: return
        val target = findNearestSelectionTarget(rawOffset) ?: return
        var (tBlock, tChar) = target

        if (handle == 1 && tChar == 0 && tBlock > sel.startBlock) {
            val previous = previousEnd(tBlock)
            if (previous != null) {
                tBlock--
                tChar = previous
            } else {
                tChar = blockLayoutRegistry[tBlock]?.text?.length?.coerceAtMost(1) ?: 1
            }
        }
        if (handle == 0 && compareSelectionPositions(tBlock, tChar, sel.endBlock, sel.endChar) < 0) {
            textSelection = sel.copy(startBlock = tBlock, startChar = tChar)
        } else if (handle == 1 && compareSelectionPositions(tBlock, tChar, sel.startBlock, sel.startChar) > 0) {
            textSelection = sel.copy(endBlock = tBlock, endChar = tChar)
        }
    }

    // At a block boundary use the previous fragment's end in source coordinates.
    private fun previousEnd(block: Int): Int? {
        val previous = blockLayoutRegistry[block - 1] ?: return null
        return (previous.sourceCharOffset + previous.text.length).takeIf { previous.text.isNotEmpty() }
    }

    fun startDrag(offset: Offset) {
        draggingHandle = null
        val target = findNearestSelectionTarget(offset)

        if (target != null) {
            val (minBlock, minOffset) = target
            val wordSelection = expandSelectionToWord(minBlock, minOffset)
            selectionAnchorRange = wordSelection
            textSelection = wordSelection
            hideSelectionMenu()
        } else {
            clearSelectionUi()
        }
    }

    fun drag(position: Offset) {
        val anchor = selectionAnchorRange ?: return
        if (textSelection == null) return
        val (block, offset) = findNearestSelectionTarget(position) ?: return
        textSelection = when {
            compareSelectionPositions(block, offset, anchor.endBlock, anchor.endChar) >= 0 -> {
                val end = if (offset == 0 && block > anchor.startBlock) previousEnd(block) else null
                if (end != null) anchor.copy(endBlock = block - 1, endChar = end)
                else anchor.copy(endBlock = block, endChar = offset)
            }
            compareSelectionPositions(block, offset, anchor.startBlock, anchor.startChar) <= 0 ->
                anchor.copy(startBlock = block, startChar = offset)
            else -> anchor
        }
    }

    fun endDrag() {
        selectionAnchorRange = null
        updateSelectionMenuFromCurrentSelection()
    }
}
