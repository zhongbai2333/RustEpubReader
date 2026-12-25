package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.*
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.NativeNote
import com.zhongbai233.epub.reader.viewmodel.LookupService
import com.zhongbai233.epub.reader.viewmodel.ReaderAnnotations
import com.zhongbai233.epub.reader.viewmodel.ReaderSettings

/** A dialog owns its text after the native selection and handles are cleared. */
internal sealed interface ReaderDialog {
    data class Lookup(val service: LookupService, val text: String) : ReaderDialog
    data class Correction(val text: String) : ReaderDialog
    data class Note(val range: TextSelectionState, val text: String) : ReaderDialog
    data class Footnote(val note: NativeNote) : ReaderDialog
}

@Composable
private fun ReaderSelection.Handle(handle: Int, anchor: Offset, color: Color) {
    val density = LocalDensity.current
    val width = 28.dp
    val height = 34.dp
    val topLeft = with(density) {
        Offset(anchor.x - width.toPx() / 2, anchor.y - if (handle == 0) height.toPx() else 0f)
    }
    val currentOrigin by rememberUpdatedState(topLeft)
    val tint = if (draggingHandle == handle) color else color.copy(alpha = 0.88f)
    Canvas(
        Modifier.offset { IntOffset(topLeft.x.toInt(), topLeft.y.toInt()) }
            .size(width, height)
            .zIndex(15f)
            .pointerInput(this, handle) {
                var position = Offset.Zero
                val finish = {
                    draggingHandle = null
                    updateSelectionMenuFromCurrentSelection()
                }
                detectDragGestures(
                    onDragStart = { offset ->
                        draggingHandle = handle
                        hideSelectionMenu()
                        position = currentOrigin + offset
                    },
                    onDrag = { change, delta ->
                        position += delta
                        updateSelectionFromHandle(handle, position)
                        change.consume()
                    },
                    onDragEnd = finish,
                    onDragCancel = finish,
                )
            },
    ) {
        val radius = 8.dp.toPx()
        val center = Offset(size.width / 2, if (handle == 0) radius else size.height - radius)
        drawLine(tint, center, Offset(center.x, if (handle == 0) size.height else 0f), radius * 0.9f)
        drawCircle(tint, radius, center)
    }
}

@Composable
internal fun ReaderSelection.Overlay(
    chapter: Int,
    settings: ReaderSettings,
    annotations: ReaderAnnotations,
    dialog: ReaderDialog?,
    showDialog: (ReaderDialog?) -> Unit,
) {
    val clipboard = LocalClipboardManager.current
    val isDarkMode = settings.isDarkMode
    fun save(range: TextSelectionState, color: String, note: String? = null) {
        annotations.addHighlight(chapter, range.startBlock, range.startChar, range.endBlock, range.endChar, color, note)
        clearSelectionUi()
    }
    getSelectionHandlePositions()?.let { (start, end) ->
        val color = if (isDarkMode) Color(0xFF64B5F6) else Color(0xFF1976D2)
        Handle(0, start, color)
        Handle(1, end, color)
    }
    SelectionFloatingMenu(
        visible = selectionMenuVisible,
        selectionRect = selectionRect,
        isDarkMode = isDarkMode,
        onAction = { choice, color ->
            val range = textSelection
            val copy = selectionCopyCallback
            hideSelectionMenu()
            when (choice) {
                SelectionAction.HIGHLIGHT -> if (range != null) save(range, color ?: "Yellow")
                SelectionAction.NOTE -> if (range != null) {
                    showDialog(ReaderDialog.Note(range, getSelectedText(range)))
                }
                SelectionAction.COPY -> {
                    if (range != null) clipboard.setText(AnnotatedString(getSelectedText(range)))
                    else copy?.invoke()
                    clearSelectionUi()
                }
                SelectionAction.DICTIONARY, SelectionAction.TRANSLATE, SelectionAction.CORRECT -> {
                    // Never consult unrelated clipboard contents for native selections.
                    val selected = when {
                        range != null -> getSelectedText(range)
                        copy != null -> { copy(); clipboard.getText()?.text.orEmpty() }
                        else -> ""
                    }
                    if (selected.isNotBlank()) {
                        val next = when (choice) {
                            SelectionAction.DICTIONARY -> ReaderDialog.Lookup(settings.dictionary, selected)
                            SelectionAction.TRANSLATE -> ReaderDialog.Lookup(settings.translation, selected)
                            else -> ReaderDialog.Correction(selected)
                        }
                        showDialog(next)
                    }
                    clearSelectionUi()
                }
            }
        },
        onDismiss = ::hideSelectionMenu,
    )
    val dismiss = { showDialog(null) }
    when (dialog) {
        null -> Unit
        is ReaderDialog.Footnote -> AlertDialog(
            onDismissRequest = dismiss,
            title = { Text(I18n.t("reader.publication_note")) },
            text = { Text(dialog.note.text, Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = { TextButton(onClick = dismiss) { Text(I18n.t("dialog.close")) } },
        )
        is ReaderDialog.Note -> NoteDialog(
            selectedText = dialog.text,
            onSaveNote = { text ->
                save(dialog.range, "Yellow", text)
                dismiss()
            },
            onDismiss = dismiss,
        )
        is ReaderDialog.Correction -> CorrectionDialog(selectedText = dialog.text, onDismiss = dismiss)
        is ReaderDialog.Lookup -> with(dialog.service) {
            NativeServiceDialog(dialog.text, url, key, kind, dismiss, model, provider)
        }
    }
}
