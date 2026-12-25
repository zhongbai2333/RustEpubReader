package com.zhongbai233.epub.reader.ui.reader

import android.animation.ValueAnimator
import androidx.activity.ComponentActivity
import androidx.lifecycle.lifecycleScope
import android.view.GestureDetector
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import android.widget.FrameLayout
import android.widget.ScrollView
import androidx.core.animation.doOnEnd
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.text.TextUtils
import android.text.Layout
import android.text.TextPaint
import android.widget.SeekBar
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.PathParser
import com.zhongbai233.epub.reader.i18n.I18n
import kotlin.math.abs
import kotlin.math.roundToInt

// All paths use the same 24-unit view box, independent of device fonts.
private enum class Glyph(val path: String) {
    BOOK("M12 6 Q7 3 2 5 V19 Q7 17 12 20 Q17 17 22 19 V5 Q17 3 12 6 V20"),
    PREV("M15 5 L8 12 L15 19"), NEXT("M9 5 L16 12 L9 19"),
    IMAGE("M5 3 H19 Q21 3 21 5 V19 Q21 21 19 21 H5 Q3 21 3 19 V5 Q3 3 5 3 Z M3 17 L9 11 L14 16 L17 13 L21 17 M17 8 A1.5 1.5 0 1 1 14 8 A1.5 1.5 0 1 1 17 8"),
    STOP("M5 5 H19 V19 H5 Z"),
    PLAY("M7 4 L20 12 L7 20 Z"), PAUSE("M6 5 H10 V19 H6 Z M14 5 H18 V19 H14 Z"),
    SETTINGS("M3 6 H21 M3 12 H21 M3 18 H21 M8 4 V8 M16 10 V14 M9 16 V20"),
    CLOSE("M6 6 L18 18 M18 6 L6 18"), MINUS("M5 12 H19"), PLUS("M5 12 H19 M12 5 V19"),
    RESIZE("M6 19 L19 6 M13 19 L19 13"),
    MOON("M21 14 A9 9 0 0 1 10 3 A9 9 0 1 0 21 14 Z"),
    SUN("M7 12 A5 5 0 1 0 17 12 A5 5 0 1 0 7 12 M12 1 V3 M12 21 V23 M1 12 H3 M21 12 H23 M4 4 L5.5 5.5 M18.5 18.5 L20 20 M20 4 L18.5 5.5 M5.5 18.5 L4 20");
    val shape = PathParser.createPathFromPathData(path)!!
}

internal enum class SpeechAction { PREVIOUS, TOGGLE, NEXT, STOP }

internal class FloatingPanel(
    private val activity: ComponentActivity,
    private val appearance: FloatingAppearance,
    captions: Boolean,
    private val onSpeech: (SpeechAction) -> Unit,
    private val onVolume: (Float) -> Unit,
    private val onResize: (FloatingLayout) -> Unit,
    private val act: (Int) -> Unit,
    private val close: () -> Unit,
    private val failure: () -> Unit,
    private val previewing: (Boolean) -> Unit,
    private val onTimingChanged: () -> Unit
) {
    private var decode: Job? = null
    private var preview: View? = null
    private var illustrated: FloatingPage? = null
    private val manager = activity.getSystemService(WindowManager::class.java)
    private val screen = activity.resources.displayMetrics
    private fun dp(value: Int) = (value * screen.density).roundToInt()
    private val box = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    private val params = WindowManager.LayoutParams(minOf(dp(352), screen.widthPixels), dp(234),
        WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
        PixelFormat.TRANSLUCENT).apply {
        gravity = Gravity.TOP or Gravity.START
        x = (screen.widthPixels - width) / 2
        y = dp(72)
    }
    private val prefs = appearance.prefs
    private val paper get() = appearance.paper
    private var opacity = prefs.getInt("opacity", 242)
    private var expanded: Pair<Int, Int>? = null
    private var paused = true
    private var narrating = captions
    private var drawer = captions
    private var settings = false
    private val settingHeight = dp(44) * 6
    private val settingRows = mutableListOf<LinearLayout>()
    private val drawerHeight = dp(50)
    private var drawerSize = if (drawer) drawerHeight else 0
    private var motion: ValueAnimator? = null
    private val tray = FrameLayout(activity)
    private val settingsBox = LinearLayout(activity).apply { orientation = LinearLayout.VERTICAL }
    private val scroll = ScrollView(activity).apply { addView(settingsBox, -1, -2) }
    private val swatches = mutableListOf<Triple<View, Boolean, Int>>()
    private val accent get() = appearance.accent
    private val ink get() = appearance.foreground
    private val muted get() = if (appearance.light) 0xff52605e.toInt() else 0xffbdcdce.toInt()
    private val icons = mutableListOf<Symbol>()

    private inner class Symbol(var icon: Glyph, val primary: Boolean, val tint: Int? = null) : View(activity) {
        private val brush = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
            strokeWidth = 2f
        }
        override fun onDraw(canvas: Canvas) {
            val scale = dp(if (primary) 21 else 19) / 24f
            canvas.translate(width / 2f, height / 2f)
            brush.style = Paint.Style.FILL
            if (primary || isPressed) {
                brush.color = if (primary) accent else (accent and 0xffffff) or 0x30202020
                canvas.drawCircle(0f, 0f, dp(if (primary) 19 else 16).toFloat(), brush)
            }
            canvas.scale(scale, scale)
            canvas.translate(-12f, -12f)
            brush.color = tint ?: when {
                primary -> if (appearance.light) Color.WHITE else 0xff103630.toInt()
                icon == Glyph.BOOK -> accent
                icon == Glyph.PREV || icon == Glyph.NEXT -> ink
                else -> muted
            }
            brush.style = if (primary) Paint.Style.FILL else Paint.Style.STROKE
            canvas.drawPath(icon.shape, brush)
        }
        override fun drawableStateChanged() { super.drawableStateChanged(); invalidate() }
    }
    private fun LinearLayout.symbol(glyph: Glyph, key: String, width: Int = 40, primary: Boolean = false,
                                    action: (() -> Unit)? = null): Symbol = Symbol(glyph, primary).also { item ->
        icons.add(item)
        item.contentDescription = I18n.t(key)
        if (action != null) item.setOnClickListener { action() }
        addView(item, LinearLayout.LayoutParams(dp(width), -1))
    }
    private fun row(height: Int) = LinearLayout(activity).also {
        it.gravity = Gravity.CENTER_VERTICAL
        box.addView(it, -1, dp(height))
    }
    private val header = row(44)
    private val title = TextView(activity).apply {
        setSingleLine()
        ellipsize = TextUtils.TruncateAt.END
        textSize = 13f
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    }
    private val counter = TextView(activity).apply { textSize = 12f; setSingleLine() }
    private val area = TextView(activity).apply {
        gravity = Gravity.START or Gravity.CENTER_VERTICAL
        setPadding(dp(18), 0, dp(18), dp(6))
        setLineSpacing(dp(4).toFloat(), 1f)
        textSize = prefs.getInt("size", 18).toFloat()
        breakStrategy = Layout.BREAK_STRATEGY_SIMPLE
        hyphenationFrequency = Layout.HYPHENATION_FREQUENCY_NONE
        addOnLayoutChangeListener { _, l, t, r, b, ol, ot, or, ob ->
            if (expanded == null && r > l && b > t && (r-l != or-ol || b-t != ob-ot)) {
                onResize(measurement())
            }
        }
        includeFontPadding = false
    }
    private val track = ChapterProgress(activity)
    private val toolbar: LinearLayout
    private val speechBar: LinearLayout
    private val auto: TextView
    private val listen: TextView
    private val gain: SeekBar
    private val volumeLabel = TextView(activity).apply { text = I18n.t("tts.volume"); textSize = 12f }
    private fun setting(key: String, min: Int, max: Int, value: Int, change: (Int) -> Unit) {
        val holder = settingRow()
        val label = TextView(activity).apply { text = I18n.t(key); textSize = 12f }
        val suffix = if (key == "floating.opacity" || key == "floating.text_transparency") "%" else ""
        val number = TextView(activity).apply { text = value.toString() + suffix; gravity = Gravity.END; textSize = 12f }
        holder.addView(label, dp(100), -2)
        holder.addView(SeekBar(activity).apply {
            contentDescription = I18n.t(key)
            this.max = max - min
            progress = value - min
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(bar: SeekBar, value: Int, user: Boolean) {
                    if (!user) return
                    number.text = (min + value).toString() + suffix
                    change(min + value)
                }
                override fun onStartTrackingTouch(bar: SeekBar) {}
                override fun onStopTrackingTouch(bar: SeekBar) {}
            })
        }, LinearLayout.LayoutParams(0, -1, 1f))
        holder.addView(number, dp(40), -2)
    }

    private fun settingRow() = LinearLayout(activity).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16), 0, dp(16), 0)
        settingsBox.addView(this, -1, dp(44))
        settingRows.add(this)
    }

    private fun colors(text: Boolean, values: List<Int>) {
        val holder = settingRow()
        val label = I18n.t(if (text) "settings.text_color" else "settings.background_color")
        holder.addView(TextView(activity).apply { this.text = label; textSize = 12f }, dp(92), -2)
        for (color in values) {
            val button = FrameLayout(activity)
            button.contentDescription = label + " #%06X".format(color and 0xffffff)
            button.setOnClickListener { appearance.select(text, color); paint() }
            val dot = View(activity)
            button.addView(dot, FrameLayout.LayoutParams(dp(23), dp(23), Gravity.CENTER))
            swatches.add(Triple(dot, text, color))
            holder.addView(button, LinearLayout.LayoutParams(0, -1, 1f))
        }
    }

    private fun expand(audio: Boolean) {
        motion?.cancel()
        val base = params.height - drawerSize
        val maxHeight = screen.heightPixels - dp(64)
        drawer = audio && !drawer
        settings = !audio && !settings
        val target = when {
            drawer -> drawerHeight
            settings -> minOf(settingHeight, (maxHeight - base).coerceAtLeast(dp(88)))
            else -> 0
        }
        if (target > 0) {
            speechBar.visibility = if (drawer) View.VISIBLE else View.GONE
            scroll.visibility = if (settings) View.VISIBLE else View.GONE
        }
        refreshControls()
        val animator = ValueAnimator.ofInt(drawerSize, target).apply {
            duration = 190
            addUpdateListener {
                drawerSize = it.animatedValue as Int
                tray.layoutParams = tray.layoutParams.apply { height = drawerSize }
                tray.alpha = if (target == 0) 1f - it.animatedFraction else it.animatedFraction
                params.height = minOf(base + drawerSize, maxOf(dp(172) + drawerSize, maxHeight))
                layout()
            }
            doOnEnd { motion = null }
        }
        motion = animator
        animator.start()
    }
    private fun LinearLayout.labelButton(action: () -> Unit) = TextView(activity).also {
        it.gravity = Gravity.CENTER
        it.textSize = 13f
        it.setSingleLine()
        it.typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        it.setOnClickListener { action() }
        addView(it, LinearLayout.LayoutParams(0, dp(36), 1f))
    }
    private val viewImage: Symbol
    private val theme: Symbol
    private val play: Symbol
    private val collapse: Symbol
    init {
        header.setPadding(dp(4), 0, dp(5), 0)
        header.symbol(Glyph.BOOK, "floating.title")
        header.addView(title, LinearLayout.LayoutParams(0, -2, 1f))
        header.addView(counter, -2, -2)
        collapse = header.symbol(Glyph.MINUS, "floating.collapse") { toggle() }
        header.symbol(Glyph.CLOSE, "floating.close") { close() }
        box.addView(area, LinearLayout.LayoutParams(-1, 0, 1f))
        box.addView(track, LinearLayout.LayoutParams(-1, dp(5)).apply { setMargins(dp(18), 0, dp(18), 0) })
        box.addView(tray, -1, drawerSize)
        speechBar = LinearLayout(activity).apply { gravity = Gravity.CENTER_VERTICAL }
        tray.addView(speechBar, -1, drawerHeight)
        tray.addView(scroll, -1, -1)
        scroll.visibility = View.GONE
        speechBar.setPadding(dp(6), 0, dp(8), 0)
        speechBar.symbol(Glyph.PREV, "tts.previous_paragraph") { onSpeech(SpeechAction.PREVIOUS) }
        play = speechBar.symbol(Glyph.PLAY, "tts.start_reading", 48, true) { onSpeech(SpeechAction.TOGGLE) }
        speechBar.symbol(Glyph.NEXT, "tts.next_paragraph") { onSpeech(SpeechAction.NEXT) }
        speechBar.symbol(Glyph.STOP, "tts.stop_reading") { onSpeech(SpeechAction.STOP) }
        gain = SeekBar(activity).apply {
            contentDescription = I18n.t("tts.volume")
            max = 100
            progress = 100
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(bar: SeekBar, value: Int, user: Boolean) {
                    if (user) onVolume(value / 100f)
                }
                override fun onStartTrackingTouch(bar: SeekBar) {}
                override fun onStopTrackingTouch(bar: SeekBar) {}
            })
        }
        speechBar.addView(volumeLabel)
        speechBar.addView(gain, LinearLayout.LayoutParams(0, -1, 1f))
        speechBar.visibility = if (drawer) View.VISIBLE else View.GONE
        if (drawer) params.height += drawerHeight
        setting("settings.font_size_label", 13, 28, prefs.getInt("size", 18)) {
            area.textSize = it.toFloat()
            prefs.edit().putInt("size", it).apply()
            onResize(measurement())
        }
        colors(false, listOf(0xff18252c, 0xff101114, 0xff342926, 0xfff7f2e8, 0xffe2eadc, 0xffffffff).map { it.toInt() })
        colors(true, listOf(0xfff3f6f5, 0xff8be3c9, 0xffffdba1, 0xff242e2c, 0xff5b4636, 0xff284b63).map { it.toInt() })
        setting("floating.text_transparency", 0, 80, appearance.transparency) {
            appearance.transparency(it)
            paint()
        }
        setting("floating.opacity", 0, 100, 100 - (opacity * 100f / 255).roundToInt()) {
            opacity = (255 * (100 - it) / 100f).roundToInt()
            prefs.edit().putInt("opacity", opacity).apply()
            paint()
        }
        setting("floating.speed", 120, 900, appearance.speed) {
            appearance.speed(it)
            onTimingChanged()
        }
        settingRow().addView(android.widget.CheckBox(activity).apply {
            text = I18n.t("floating.images")
            isChecked = appearance.showImages
            setOnCheckedChangeListener { _, checked ->
                appearance.images(checked)
                onResize(measurement())
            }
        }, -1, -1)
        setting("floating.image_seconds", 1, 30, appearance.imageSeconds) {
            appearance.duration(it)
            onTimingChanged()
        }
        toolbar = row(54)
        toolbar.setPadding(dp(5), 0, dp(5), 0)
        theme = toolbar.symbol(Glyph.SUN, "floating.theme") {
            appearance.toggle()
            paint()
        }
        auto = toolbar.labelButton { act(0) }
        listen = toolbar.labelButton { expand(true) }
        viewImage = toolbar.symbol(Glyph.IMAGE, "floating.preview") {
            val body = area.text as? android.text.Spanned
            body?.getSpans(0, body.length, ImageBand::class.java)
                ?.firstNotNullOfOrNull { it.bitmap }?.let { preview(it) }
        }.apply {
            visibility = View.GONE
            if (Build.VERSION.SDK_INT >= 26) tooltipText = contentDescription
        }
        toolbar.symbol(Glyph.SETTINGS, "floating.settings") { expand(false) }
        drag(toolbar.symbol(Glyph.RESIZE, "floating.resize"), resize = true)
        drag(title)
        drag(area, turn = true)
        paint()
    }

    fun measurement(): FloatingLayout {
        val w = area.width.takeIf { it > 0 } ?: params.width
        val h = area.height.takeIf { it > 0 } ?: (params.height - dp(44) - dp(54) - dp(5) - drawerSize)
        return FloatingLayout((w - area.paddingLeft - area.paddingRight).coerceAtLeast(1),
            (h - area.paddingTop - area.paddingBottom).coerceAtLeast(1), TextPaint().apply { set(area.paint) }, area.lineSpacingExtra,
            Build.VERSION.SDK_INT >= 28 && area.isFallbackLineSpacing,
            if (Build.VERSION.SDK_INT >= 35) area.minimumFontMetrics else null,
            Build.VERSION.SDK_INT >= 35 && area.useBoundsForWidth)
    }
    fun show() = manager.addView(box, params)
    fun dismiss() {
        decode?.cancel()
        motion?.cancel()
        preview?.let { if (it.isAttachedToWindow) manager.removeViewImmediate(it) }
        preview = null
        if (box.isAttachedToWindow) manager.removeViewImmediate(box)
    }
    private fun preview(image: android.graphics.Bitmap) {
        if (preview != null) return
        val layer = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(0xff151c23.toInt())
                cornerRadius = dp(18).toFloat()
            }
            setPadding(dp(10), 0, dp(10), dp(12))
        }
        fun closePreview() {
            if (preview !== layer) return
            preview = null
            box.visibility = View.VISIBLE
            if (layer.isAttachedToWindow) manager.removeViewImmediate(layer)
            previewing(false)
        }
        val bar = LinearLayout(activity).apply { gravity = Gravity.CENTER_VERTICAL }
        val percent = TextView(activity).apply {
            textSize = 14f
            gravity = Gravity.CENTER
            setTextColor(0xff8be3c9.toInt())
            text = "100%"
        }
        val picture = FloatingImagePreview(activity, image, { zoom ->
            percent.text = "${(zoom * 100).roundToInt()}%"
        }, ::closePreview)
        fun button(glyph: Glyph, key: String, click: () -> Unit) {
            bar.addView(Symbol(glyph, false, 0xffe2eeee.toInt()).apply {
                contentDescription = I18n.t(key)
                setOnClickListener { click() }
            }, dp(44), -1)
        }
        bar.addView(TextView(activity).apply {
            text = I18n.t("floating.preview")
            setTextColor(0xffe2eeee.toInt())
            textSize = 14f
            setPadding(dp(7), 0, 0, 0)
            setSingleLine()
            ellipsize = TextUtils.TruncateAt.END
        }, LinearLayout.LayoutParams(0, -2, 1f))
        button(Glyph.MINUS, "floating.zoom_out") { picture.scaleBy(1f / 1.5f) }
        bar.addView(percent, dp(54), -2)
        button(Glyph.PLUS, "floating.zoom_in") { picture.scaleBy(1.5f) }
        button(Glyph.CLOSE, "common.close", ::closePreview)
        layer.addView(bar, -1, dp(46))
        layer.addView(picture, LinearLayout.LayoutParams(-1, 0, 1f))
        val width = (screen.widthPixels * 0.95f).roundToInt()
        val fitted = (width - dp(20)) * (image.height.toFloat() / image.width)
        val height = minOf(screen.heightPixels * 0.82f, maxOf(dp(190).toFloat(), fitted) + dp(58))
        val bounds = WindowManager.LayoutParams(width, height.roundToInt(),
            params.type, params.flags, PixelFormat.TRANSLUCENT)
        runCatching { manager.addView(layer, bounds) }.onSuccess {
            preview = layer
            box.visibility = View.INVISIBLE
            previewing(true)
        }.onFailure { failure() }
    }
    fun update(chapterIndex: Int, chapter: String, position: String, page: FloatingPage?, text: String, progress: Float, stopped: Boolean, speaking: Boolean) {
        title.text = chapter
        counter.text = position
        if (page == null || page !== illustrated) {
            decode?.cancel()
            illustrated = page
            viewImage.visibility = View.GONE
            if (page == null) area.text = text else {
                val (body, bands) = page.illustratedText(measurement())
                area.text = body
                if (bands.isNotEmpty()) decode = activity.lifecycleScope.launch {
                    for (band in bands) {
                        band.load()
                        if (band.bitmap != null) viewImage.visibility = View.VISIBLE
                        area.invalidate()
                    }
                }
            }
        }
        track.update(chapterIndex, progress, !stopped)
        paused = stopped
        narrating = speaking
        refreshControls()
    }
    private fun refreshControls() {
        area.setTextColor(appearance.ink(narrating))
        play.icon = if (!narrating || paused) Glyph.PLAY else Glyph.PAUSE
        play.contentDescription = I18n.t(when {
            !narrating -> "tts.start_reading"
            paused -> "tts.resume_reading"
            else -> "tts.pause_reading"
        })
        play.invalidate()
        val timed = !paused && !narrating
        auto.visibility = if (narrating) View.GONE else View.VISIBLE
        auto.text = I18n.t(if (timed) "floating.auto_stop" else "floating.auto")
        auto.setTextColor(if (timed) accent else ink)
        auto.background = GradientDrawable().apply {
            setColor((accent and 0xffffff) or (if (timed) 0x39000000 else 0x18000000))
            cornerRadius = dp(16).toFloat()
        }
        listen.text = (if (drawer) "⌄  " else "⌃  ") + I18n.t("floating.listen")
        listen.setTextColor(if (narrating || drawer) accent else ink)
        gain.progressTintList = android.content.res.ColorStateList.valueOf(accent)
        gain.thumbTintList = gain.progressTintList
        gain.progressBackgroundTintList = android.content.res.ColorStateList.valueOf(
            (muted and 0xffffff) or 0x66000000)
        volumeLabel.setTextColor(muted)
        for (row in settingRows) for (i in 0 until row.childCount) {
            when (val view = row.getChildAt(i)) {
                is TextView -> view.setTextColor(ink)
                is SeekBar -> {
                    view.progressTintList = gain.progressTintList
                    view.thumbTintList = gain.thumbTintList
                    view.progressBackgroundTintList = gain.progressBackgroundTintList
                }
            }
        }
        for (index in listOf(0, 2, 3)) speechBar.getChildAt(index).apply {
            isEnabled = narrating
            alpha = if (narrating) 1f else 0.35f
        }
    }
    private fun paint() {
        val colors = if (appearance.customBackground) intArrayOf(appearance.background, appearance.background)
            else if (paper) intArrayOf(0xfffaf6ec.toInt(), 0xfff4eddf.toInt())
            else intArrayOf(0xff213338.toInt(), 0xff131c25.toInt())
        box.background = GradientDrawable(GradientDrawable.Orientation.TL_BR,
            colors.map { (it and 0xffffff) or (opacity shl 24) }.toIntArray()).apply {
            cornerRadius = dp(20).toFloat()
            setStroke(1, (muted and 0xffffff) or ((opacity / 3) shl 24))
        }
        title.setTextColor(accent)
        counter.setTextColor(muted)
        refreshControls()
        val shadow = if (Color.luminance(appearance.ink(narrating)) < 0.32) Color.WHITE else Color.BLACK
        area.setShadowLayer(if (opacity < 200) 4f else 0f, 0f, 1f,
            (shadow and 0xffffff) or (Color.alpha(appearance.ink(narrating)) shl 24))
        track.light = appearance.light
        for ((dot, text, color) in swatches) {
            val selected = if (text) appearance.ink(false) or Color.BLACK else appearance.background
            dot.background = GradientDrawable().apply {
                shape = GradientDrawable.OVAL
                setColor(color)
                if (selected == color) setStroke(dp(3), accent)
                else setStroke(1, muted)
            }
            (dot.parent as View).isSelected = selected == color
        }
        theme.icon = if (paper) Glyph.MOON else Glyph.SUN
        icons.forEach { it.invalidate() }
    }
    private fun toggle() {
        motion?.end()
        val size = expanded
        if (size == null) {
            expanded = params.width to params.height
            params.width = dp(49); params.height = dp(44)
            if (!paused) { if (narrating) onSpeech(SpeechAction.TOGGLE) else act(0) }
        } else {
            params.width = size.first; params.height = size.second
            expanded = null
        }
        val visibility = if (size == null) View.GONE else View.VISIBLE
        for (i in 0 until header.childCount) header.getChildAt(i).takeUnless { it === collapse }?.visibility = visibility
        collapse.icon = if (size == null) Glyph.PLUS else Glyph.MINUS
        collapse.invalidate()
        listOf(area, track, tray, toolbar).forEach { it.visibility = visibility }
        layout()
    }
    private fun layout() {
        params.x = params.x.coerceIn(0, (screen.widthPixels - params.width).coerceAtLeast(0))
        params.y = params.y.coerceIn(0, (screen.heightPixels - params.height - dp(48)).coerceAtLeast(0))
        runCatching { manager.updateViewLayout(box, params) }.onFailure { failure() }
    }
    private fun drag(view: View, resize: Boolean = false, turn: Boolean = false) {
        var x = 0f; var y = 0f; var a = 0; var b = 0
        val taps = if (!turn) null else GestureDetector(activity, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(e: MotionEvent) = true
            override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
                if (box.isAttachedToWindow && preview == null) act(if (e.x < view.width / 2) -1 else 1)
                return true
            }
            override fun onDoubleTap(e: MotionEvent): Boolean {
                area.imageAt(e.y)?.let { preview(it) }
                return true
            }
        })
        view.setOnTouchListener { _, event ->
            val hasImages = illustrated?.images?.isNotEmpty() == true
            if (hasImages) taps?.onTouchEvent(event)
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    motion?.end()
                    x = event.rawX; y = event.rawY
                    a = if (resize) params.width else params.x
                    b = if (resize) params.height else params.y
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (event.rawX - x).toInt(); val dy = (event.rawY - y).toInt()
                    if (resize) {
                        params.width = (a + dx).coerceIn(minOf(dp(312), screen.widthPixels), screen.widthPixels)
                        val minHeight = dp(172) + drawerSize
                        params.height = (b + dy).coerceIn(minHeight, maxOf(minHeight, screen.heightPixels - dp(112)))
                    } else { params.x = a + dx; params.y = b + dy }
                    layout()
                }
                MotionEvent.ACTION_UP -> if (turn && !hasImages && abs(event.rawX - x) < dp(6) && abs(event.rawY - y) < dp(6)) {
                    act(if (event.x < view.width / 2) -1 else 1)
                }
            }
            true
        }
    }
}
