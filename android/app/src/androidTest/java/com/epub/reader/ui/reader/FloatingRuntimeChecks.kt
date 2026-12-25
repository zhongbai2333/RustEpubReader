package com.zhongbai233.epub.reader.ui.reader

import android.app.Activity
import android.app.Instrumentation
import android.os.Bundle
import android.text.TextPaint
import android.util.TypedValue
import android.view.View
import android.widget.TextView
import com.zhongbai233.epub.reader.model.*
import kotlinx.coroutines.runBlocking

internal object FloatingRuntimeChecks {
    fun run(test: Instrumentation) {
        val result = runCatching {
            val blocks = listOf(
                ContentBlock.Paragraph(listOf(TextSpan("山谷来信".repeat(6))),
                    nativeStyle = NativeStyle(indentLength = NativeDimension(em = 1.5f))),
                ContentBlock.Paragraph(listOf(TextSpan("下一段")), nativeStyle = NativeStyle(indent = 0f))
            )
            val paint = TextPaint().apply { textSize = 40f; density = 1f }
            val layout = FloatingLayout(320, 500, paint, 0f, false, null, false)
            val rows = runBlocking { layout.measure(0, blocks, 2) }
            check(rows[0].end == 6 && rows[1].start.charOffset == 6)
            val screen = rows.screens(500).single()
            val source = android.graphics.Bitmap.createBitmap(64, 32, android.graphics.Bitmap.Config.ARGB_8888)
            source.eraseColor(android.graphics.Color.GREEN)
            val out = java.io.ByteArrayOutputStream()
            source.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, out)
            val png = android.util.Base64.encodeToString(out.toByteArray(), android.util.Base64.NO_WRAP)
            val media = listOf(ChapterImage(0, false, png), ChapterImage(0, true, png))
            val mixed = runBlocking { layout.measure(0, blocks + ContentBlock.Image(png), 2, media) }
            check(mixed.mapNotNull { it.image?.id } == listOf(0, 1, 2))
            check(mixed.first().image != null && mixed.last().image != null)
            val plain = runBlocking { layout.measure(0, blocks + ContentBlock.Image(png), 2, media, false) }
            check(plain == rows)
            val illustrated = mixed.screens(500).single()
            check(illustrated.delayMs(300, 5, false) == 5400L)
            check(screen.copy(text = "读😀书。\n第二行!").delayMs(300, 5, true) == 4540L)
            val (art, bands) = illustrated.illustratedText(layout)
            runBlocking { for (band in bands) band.load() }
            check(bands.size == 3 && bands.all { it.bitmap != null })
            var rendered: Result<Unit>? = null
            test.runOnMainSync {
                rendered = runCatching {
                    for (pictures in listOf(false, true)) {
                        val view = TextView(test.targetContext)
                        view.setTextSize(TypedValue.COMPLEX_UNIT_PX, 40f)
                        view.text = if (pictures) art else screen.overlayText(layout)
                        view.measure(View.MeasureSpec.makeMeasureSpec(320, View.MeasureSpec.EXACTLY),
                            View.MeasureSpec.makeMeasureSpec(500, View.MeasureSpec.EXACTLY))
                        view.layout(0, 0, 320, 500)
                        val lines = view.layout
                        if (pictures) {
                            check(lines.lineCount == mixed.size) { "lines=${lines.lineCount} rows=${mixed.size}" }
                            val raw = android.graphics.Bitmap.createBitmap(320, 500, android.graphics.Bitmap.Config.ARGB_8888)
                            view.draw(android.graphics.Canvas(raw))
                            check(raw.getPixel(160, 12) == android.graphics.Color.GREEN)
                            check(view.imageAt(12f) != null)
                            continue
                        }
                        val first = lines.getPrimaryHorizontal(view.text.indexOf('山'))
                        check(first == 60f) { "first=$first" }
                        check(lines.getLineLeft(1) == 0f && lines.getLineLeft(lines.lineCount - 1) == 0f)
                        check(lines.lineCount == rows.size)
                    }
                }
            }
            checkNotNull(rendered).getOrThrow()
        }
        test.finish(if (result.isSuccess) Activity.RESULT_OK else Activity.RESULT_CANCELED,
            Bundle().apply { putString("floating", result.exceptionOrNull()?.stackTraceToString() ?: "passed") })
    }
}
