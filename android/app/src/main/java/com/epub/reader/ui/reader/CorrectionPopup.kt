package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.zhongbai233.epub.reader.csc.CorrectionStatus
import com.zhongbai233.epub.reader.csc.CscBlockCorrection
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.ui.theme.ReaderGeometry

@Composable
internal fun CorrectionPopup(
    correction: CscBlockCorrection, position: Offset,
    save: (CscBlockCorrection, CorrectionStatus) -> Unit,
    dismiss: () -> Unit,
) {
    fun choose(status: CorrectionStatus) {
        save(correction, status)
        dismiss()
    }
    val density = LocalDensity.current
    Popup(
        alignment = Alignment.TopStart,
        offset =
            with(density) {
                IntOffset(
                    position.x.toInt(),
                    (position.y - 48.dp.toPx()).toInt(),
                )
            },
        onDismissRequest = dismiss,
        properties = PopupProperties(focusable = true),
    ) {
        Surface(
            shape = ReaderGeometry.Shape,
            tonalElevation = 4.dp,
            shadowElevation = 4.dp,
            color = MaterialTheme.colorScheme.surface,
        ) {
            Column(modifier = Modifier.padding(12.dp)) {
                Text(
                    text = "${correction.original} → ${correction.corrected}",
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier.padding(bottom = 8.dp),
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilledTonalButton(
                        onClick = {
                            choose(CorrectionStatus.ACCEPTED)
                        },
                        colors =
                            ButtonDefaults.filledTonalButtonColors(
                                containerColor = Color(0xFF4CAF50).copy(alpha = 0.15f)
                            ),
                        shape = ReaderGeometry.Shape,
                        contentPadding = ReaderGeometry.ButtonPadding,
                    ) {
                        Text("✓ ${I18n.t("csc.accept")}")
                    }
                    FilledTonalButton(
                        onClick = {
                            choose(CorrectionStatus.REJECTED)
                        },
                        colors =
                            ButtonDefaults.filledTonalButtonColors(
                                containerColor = Color(0xFFF44336).copy(alpha = 0.15f)
                            ),
                        shape = ReaderGeometry.Shape,
                        contentPadding = ReaderGeometry.ButtonPadding,
                    ) {
                        Text("✗ ${I18n.t("csc.revert")}")
                    }
                    FilledTonalButton(
                        onClick = {
                            choose(CorrectionStatus.IGNORED)
                        },
                        shape = ReaderGeometry.Shape,
                        contentPadding = ReaderGeometry.ButtonPadding,
                    ) {
                        Text(I18n.t("csc.ignore"))
                    }
                }
            }
        }
    }
}
