package com.zhongbai233.epub.reader.ui.reader

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.view.View
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import com.zhongbai233.epub.reader.i18n.I18n
import kotlin.math.roundToInt

// Separate day/night overrides. Only body text uses the selected ink and alpha.
internal class FloatingAppearance(context: Context) {
    val prefs = context.getSharedPreferences("floating.panel", Context.MODE_PRIVATE)
    var speed by mutableIntStateOf(prefs.getInt("speed", 300).coerceIn(120, 900))
        private set
    fun speed(value: Int) {
        speed = value.coerceIn(120, 900)
        prefs.edit().putInt("speed", speed).apply()
    }
    var showImages by mutableStateOf(prefs.getBoolean("images", true))
        private set
    var imageSeconds by mutableIntStateOf(prefs.getInt("imageSeconds", 5).coerceIn(1, 30))
        private set
    fun images(value: Boolean) {
        showImages = value
        prefs.edit().putBoolean("images", value).apply()
    }
    fun duration(seconds: Int) {
        imageSeconds = seconds.coerceIn(1, 30)
        prefs.edit().putInt("imageSeconds", imageSeconds).apply()
    }
    var paper = prefs.getBoolean("paper", false)
        private set
    private val prefix get() = if (paper) "light." else "dark."
    val background get() = prefs.getInt(prefix + "background", if (paper) 0xfffaf6ec.toInt() else 0xff18252c.toInt())
    val customBackground get() = prefs.contains(prefix + "background")
    val light get() = Color.luminance(background) > 0.32
    val accent get() = if (light) 0xff196958.toInt() else 0xff8be3c9.toInt()
    val foreground get() = if (light) 0xff242e2c.toInt() else 0xfff3f6f5.toInt()
    val transparency get() = prefs.getInt("textTransparency", 0).coerceIn(0, 80)
    fun ink(captions: Boolean): Int {
        val color = prefs.getInt(prefix + "ink", if (captions) accent else foreground)
        return (color and 0xffffff) or (((100 - transparency) * 255 / 100) shl 24)
    }
    fun select(ink: Boolean, color: Int) {
        prefs.edit().putInt(prefix + if (ink) "ink" else "background", color or Color.BLACK).apply()
    }
    fun transparency(value: Int) {
        prefs.edit().putInt("textTransparency", value.coerceIn(0, 80)).apply()
    }
    fun toggle() {
        paper = !paper
        prefs.edit().putBoolean("paper", paper).apply()
    }
    fun reset() {
        prefs.edit().remove(prefix + "background").remove(prefix + "ink").remove("textTransparency").apply()
    }
}

@Composable
internal fun FloatingColorSettings(appearance: FloatingAppearance) {
    var expanded by remember { mutableStateOf(false) }
    var editingInk by remember { mutableStateOf<Boolean?>(null) }
    var paper by remember { mutableIntStateOf(appearance.background) }
    var inkColor by remember { mutableIntStateOf(appearance.ink(false) or Color.BLACK) }
    var transparency by remember { mutableIntStateOf(appearance.transparency) }
    TextButton(onClick = { expanded = !expanded }) {
        Text(I18n.t("floating.settings") + if (expanded) "  ⌃" else "  ⌄")
    }
    AnimatedVisibility(expanded) {
        Column {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(I18n.t("floating.images"), Modifier.weight(1f))
                Switch(appearance.showImages, appearance::images)
            }
            if (appearance.showImages) {
                Text(I18n.t("floating.image_seconds") + "  " + appearance.imageSeconds)
                Slider(appearance.imageSeconds.toFloat(), { appearance.duration(it.roundToInt()) },
                    valueRange = 1f..30f, steps = 28)
            }
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                for (ink in listOf(false, true)) {
                    val label = I18n.t(if (ink) "settings.text_color" else "settings.background_color")
                    Text(label, Modifier.weight(1f))
                    AppearanceColorButton(if (ink) inkColor else paper, label) {
                        editingInk = ink
                    }
                }
            }
            Text(I18n.t("floating.text_transparency") + "  $transparency%")
            Slider(transparency.toFloat(), {
                transparency = it.roundToInt()
                appearance.transparency(transparency)
            }, valueRange = 0f..80f)
            TextButton(onClick = {
                appearance.reset()
                transparency = 0
                paper = appearance.background
                inkColor = appearance.ink(false)
                expanded = false
            }) {
                Text(I18n.t("appearance.reset_custom"))
            }
        }
    }
    editingInk?.let { ink ->
        AppearanceColorPicker(if (ink) inkColor else paper,
            I18n.t(if (ink) "settings.text_color" else "settings.background_color"),
            if (ink) ReaderColorPalette.ink else ReaderColorPalette.paper,
            onDismiss = { editingInk = null }, onChoose = {
                appearance.select(ink, it)
                paper = appearance.background
                inkColor = appearance.ink(false) or Color.BLACK
                editingInk = null
            })
    }
}

internal class ChapterProgress(context: Context) : View(context) {
    private val brush = Paint(Paint.ANTI_ALIAS_FLAG)
    private var amount = 0f
    private var target = -1f
    private var chapter = -1
    private var motion: ValueAnimator? = null
    var light = false
        set(value) { field = value; invalidate() }

    fun update(chapter: Int, fraction: Float, smooth: Boolean) {
        val next = fraction.coerceIn(0f, 1f)
        if (target == next && chapter == this.chapter) return
        motion?.cancel()
        if (chapter != this.chapter || !isAttachedToWindow) {
            amount = next
            invalidate()
        } else {
            motion = ValueAnimator.ofFloat(amount, next).apply {
                duration = if (smooth) 420 else 160
                addUpdateListener { amount = it.animatedValue as Float; invalidate() }
                start()
            }
        }
        this.chapter = chapter
        target = next
    }

    override fun onDraw(canvas: Canvas) {
        val h = height.toFloat()
        brush.color = if (light) 0xff56666e.toInt() else 0xff415460.toInt()
        canvas.drawRoundRect(0f, 0f, width.toFloat(), h, h / 2, h / 2, brush)
        brush.color = if (light) 0xff08a988.toInt() else 0xff8be3c9.toInt()
        canvas.drawRoundRect(0f, 0f, (amount * width).coerceAtLeast(h / 2), h, h / 2, h / 2, brush)
    }

    override fun onDetachedFromWindow() {
        motion?.cancel()
        amount = target.coerceAtLeast(0f)
        super.onDetachedFromWindow()
    }
}
