package com.zhongbai233.epub.reader.ui.reader

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

internal fun Context.batteryPercentOrNull(): Int? {
    val intent = registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) ?: return null
    val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
    val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
    if (level < 0 || scale <= 0) return null
    return ((level * 100f) / scale).toInt().coerceIn(0, 100)
}

@Composable
internal fun ImmersiveStatusBadge(
    text: String,
    batteryPercent: Int?,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
    val subtleColor = textColor.copy(alpha = 0.58f)
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Text(
            text = text,
            color = subtleColor,
            fontSize = 11.sp,
            maxLines = 1,
        )
        BatteryGlyph(
            percent = batteryPercent,
            color = subtleColor,
            modifier = Modifier.size(width = 18.dp, height = 9.dp),
        )
    }
}

@Composable
private fun BatteryGlyph(
    percent: Int?,
    color: Color,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier) {
        val strokeWidth = 1.2.dp.toPx()
        val capWidth = 2.dp.toPx()
        val bodyWidth = size.width - capWidth - strokeWidth
        val bodyHeight = size.height
        val corner = androidx.compose.ui.geometry.CornerRadius(2.dp.toPx(), 2.dp.toPx())
        drawRoundRect(
            color = color,
            topLeft = Offset.Zero,
            size = Size(bodyWidth, bodyHeight),
            cornerRadius = corner,
            style = androidx.compose.ui.graphics.drawscope.Stroke(width = strokeWidth),
        )
        drawRoundRect(
            color = color,
            topLeft = Offset(bodyWidth + 0.8.dp.toPx(), bodyHeight * 0.28f),
            size = Size(capWidth, bodyHeight * 0.44f),
            cornerRadius = androidx.compose.ui.geometry.CornerRadius(0.8.dp.toPx(), 0.8.dp.toPx()),
        )
        if (percent == null) {
            drawLine(color, Offset(bodyWidth * 0.32f, bodyHeight * 0.5f),
                Offset(bodyWidth * 0.68f, bodyHeight * 0.5f), strokeWidth)
        }
        val fillWidth = (bodyWidth - strokeWidth * 2f) * ((percent ?: 0).coerceIn(0, 100) / 100f)
        if (fillWidth > 0f) {
            drawRoundRect(
                color = color,
                topLeft = Offset(strokeWidth, strokeWidth),
                size = Size(fillWidth, bodyHeight - strokeWidth * 2f),
                cornerRadius = androidx.compose.ui.geometry.CornerRadius(1.dp.toPx(), 1.dp.toPx()),
            )
        }
    }
}
