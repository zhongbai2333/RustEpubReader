package com.zhongbai233.epub.reader.ui.reader

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.text.SpannableString
import android.text.Spanned
import android.text.style.ReplacementSpan
import android.view.GestureDetector
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.View
import android.widget.TextView
import com.zhongbai233.epub.reader.i18n.I18n
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

// Measure first. Decode only the images on the current page, using the main
// reader's bounded cache. Finishing a decode never changes a line break.
internal class ImageBand(val item: PageImage, private val width: Int, spacing: Int) : ReplacementSpan() {
    private val height = (item.height - spacing).coerceAtLeast(1)
    private val brush = Paint(Paint.FILTER_BITMAP_FLAG)
    var bitmap: Bitmap? = null
        private set
    private var failed = false

    suspend fun load() {
        bitmap = withContext(Dispatchers.Default) { ReaderImageCache.load(item.image.data) }
        failed = bitmap == null
    }

    override fun getSize(paint: Paint, text: CharSequence, start: Int, end: Int, fm: Paint.FontMetricsInt?): Int {
        fm?.apply { top = -height; ascent = -height; descent = 0; bottom = 0 }
        return width
    }

    override fun draw(canvas: Canvas, text: CharSequence, start: Int, end: Int, x: Float,
                      top: Int, y: Int, bottom: Int, paint: Paint) {
        val image = bitmap
        if (image != null) {
            val scale = minOf(width.toFloat() / image.width, height.toFloat() / image.height)
            val dx = (width - image.width * scale) / 2
            val dy = (height - image.height * scale) / 2
            canvas.drawBitmap(image, null, RectF(x + dx, y - height + dy, x + width - dx, y - dy), brush)
        } else {
            val label = if (failed) item.image.alt?.takeIf { it.isNotBlank() } ?: I18n.t("reader.image_load_failed") else "…"
            val clipped = android.text.TextUtils.ellipsize(label, android.text.TextPaint(paint), width.toFloat(),
                android.text.TextUtils.TruncateAt.END).toString()
            canvas.drawText(clipped, x + (width - paint.measureText(clipped)) / 2,
                y - height / 2f - (paint.ascent() + paint.descent()) / 2, paint)
        }
    }
}

internal fun TextView.imageAt(y: Float): Bitmap? {
    val content = text as? Spanned ?: return null
    val lines = layout ?: return null
    val lineY = y.toInt() - totalPaddingTop
    if (lineY !in 0 until lines.height) return null
    val start = lines.getLineStart(lines.getLineForVertical(lineY))
    return content.getSpans(start, start + 1, ImageBand::class.java).firstOrNull()?.bitmap
}

internal fun FloatingPage.illustratedText(layout: FloatingLayout): Pair<CharSequence, List<ImageBand>> {
    val body = overlayText(layout)
    if (images.isEmpty()) return body to emptyList()
    val content = SpannableString(body)
    val bands = images.map { item ->
        ImageBand(item, layout.width, layout.spacing.toInt()).also {
            content.setSpan(it, item.offset, item.offset + 1, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
    }
    return content to bands
}

internal class FloatingImagePreview(
    context: Context, private val bitmap: Bitmap, private val onZoom: (Float) -> Unit, close: () -> Unit
) : View(context) {
    private val brush = Paint(Paint.FILTER_BITMAP_FLAG)
    private var zoom = 1f
    private var dx = 0f
    private var dy = 0f
    fun scaleBy(factor: Float, focusX: Float = width / 2f, focusY: Float = height / 2f) {
        val next = (zoom * factor).coerceIn(1f, 6f)
        val ratio = next / zoom
        dx = dx * ratio + (focusX - width / 2f) * (1 - ratio)
        dy = dy * ratio + (focusY - height / 2f) * (1 - ratio)
        zoom = next
        onZoom(next)
        invalidate()
    }

    private val pinch = ScaleGestureDetector(context, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
        override fun onScale(detector: ScaleGestureDetector): Boolean {
            scaleBy(detector.scaleFactor, detector.focusX, detector.focusY)
            return true
        }
    })
    private val gestures = GestureDetector(context, object : GestureDetector.SimpleOnGestureListener() {
        override fun onDown(e: MotionEvent) = true
        override fun onDoubleTap(e: MotionEvent): Boolean { close(); return true }
        override fun onScroll(e1: MotionEvent?, e2: MotionEvent, distanceX: Float, distanceY: Float): Boolean {
            if (!pinch.isInProgress) { dx -= distanceX; dy -= distanceY; invalidate() }
            return true
        }
    })
    override fun onTouchEvent(event: MotionEvent): Boolean {
        pinch.onTouchEvent(event)
        gestures.onTouchEvent(event)
        return true
    }
    override fun onDraw(canvas: Canvas) {
        val scale = zoom * minOf(width.toFloat() / bitmap.width, height.toFloat() / bitmap.height)
        val w = bitmap.width * scale / 2
        val h = bitmap.height * scale / 2
        val maxX = (w - width / 2f).coerceAtLeast(0f)
        val maxY = (h - height / 2f).coerceAtLeast(0f)
        dx = dx.coerceIn(-maxX, maxX)
        dy = dy.coerceIn(-maxY, maxY)
        val x = width / 2f + dx
        val y = height / 2f + dy
        canvas.drawBitmap(bitmap, null, RectF(x - w, y - h, x + w, y + h), brush)
    }
}
