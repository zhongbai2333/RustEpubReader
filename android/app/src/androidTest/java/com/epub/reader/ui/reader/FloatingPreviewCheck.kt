package com.zhongbai233.epub.reader.ui.reader

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Rect
import android.os.Bundle
import android.os.SystemClock
import android.view.InputDevice
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.inspector.WindowInspector
import android.widget.TextView
import androidx.core.view.descendants
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import com.zhongbai233.epub.reader.model.ReaderLocation
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel
import com.zhongbai233.epub.reader.MainActivity
import com.zhongbai233.epub.reader.i18n.I18n
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

// Only the isolated debug application may start the overlay from an intent.
internal object FloatingPreviewCheck {
    // Use independent chapters so a saved position from a previous run cannot
    // determine whether we first see an illustration or several pages of text.
    private fun writeFixture(file: File) {
        ZipOutputStream(file.outputStream()).use { zip ->
            fun entry(name: String, text: String) {
                zip.putNextEntry(ZipEntry(name))
                zip.write(text.toByteArray())
                zip.closeEntry()
            }
            entry("mimetype", "application/epub+zip")
            entry("META-INF/container.xml", """
                <container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
                <rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>
            """.trimIndent())
            entry("book.opf", """
                <package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
                <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
                <dc:identifier id="id">floating-test</dc:identifier><dc:title>浮窗测试</dc:title><dc:language>zh</dc:language>
                </metadata><manifest>
                <item id="start" href="start.xhtml" media-type="application/xhtml+xml"/>
                <item id="image" href="image.xhtml" media-type="application/xhtml+xml"/>
                <item id="text" href="text.xhtml" media-type="application/xhtml+xml"/>
                <item id="art" href="art.png" media-type="image/png"/>
                </manifest><spine><itemref idref="start"/><itemref idref="image"/><itemref idref="text"/></spine></package>
            """.trimIndent())
            fun chapter(name: String, title: String, body: String) = entry("$name.xhtml",
                """<html xmlns="http://www.w3.org/1999/xhtml"><head><title>$title</title></head><body>$body</body></html>""")
            chapter("start", "开篇", "<p>第一章</p>")
            chapter("image", "插图", """<p><img src="art.png" alt="插图"/></p><p>插图后正文。</p>""")
            chapter("text", "正文", (1..80).joinToString("") { "<p>第$it 段，沿着山间小路走到河边。</p>" })
            zip.putNextEntry(ZipEntry("art.png"))
            val bitmap = Bitmap.createBitmap(900, 900, Bitmap.Config.ARGB_8888)
            bitmap.eraseColor(android.graphics.Color.BLUE)
            check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, zip))
            bitmap.recycle()
            zip.closeEntry()
        }
    }

    fun run(test: Instrumentation, withPreview: Boolean) {
        val chapter = if (withPreview) 1 else 2
        val context = test.targetContext
        val result = runCatching {
            check(context.packageName == "local.reader.floating" && android.os.Build.VERSION.SDK_INT >= 29)
            check(android.provider.Settings.canDrawOverlays(context))
            writeFixture(File(context.cacheDir, "floating-test.epub"))
            val host = test.startActivitySync(Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK)
                .putExtra("floating_preview", true).putExtra("preview_overlay", true)
                .putExtra("floating_fixture", true).putExtra("preview_chapter", chapter)) as MainActivity

            fun find(label: String, condition: (View) -> Boolean): View {
                repeat(150) {
                    var hit: View? = null
                    test.runOnMainSync {
                        hit = WindowInspector.getGlobalWindowViews().filterIsInstance<ViewGroup>()
                            .flatMap { it.descendants }.firstOrNull { it.isShown && it.width > 0 && condition(it) }
                    }
                    hit?.let { return it }
                    Thread.sleep(60)
                }
                error("Missing $label")
            }
            fun awaitDismissed(view: View) {
                repeat(100) {
                    var attached = false
                    test.runOnMainSync { attached = view.isAttachedToWindow }
                    if (!attached) return
                    Thread.sleep(30)
                }
                error("Window did not close")
            }
            fun rect(view: View): Rect {
                val bounds = Rect()
                test.runOnMainSync {
                    val start = IntArray(2)
                    view.getLocationOnScreen(start)
                    bounds.set(start[0], start[1], start[0] + view.width, start[1] + view.height)
                }
                return bounds
            }
            fun capture(view: View, name: String) {
                Thread.sleep(180)
                val bounds = rect(view.rootView)
                val screen = test.uiAutomation.takeScreenshot()
                val window = Bitmap.createBitmap(screen, bounds.left, bounds.top, bounds.width(), bounds.height())
                File(context.cacheDir, "$name.png").outputStream().use {
                    check(window.compress(Bitmap.CompressFormat.PNG, 100, it))
                }
                window.recycle()
                screen.recycle()
            }
            fun tap(view: View, count: Int = 1, xFraction: Float = 0.5f) {
                val bounds = rect(view)
                repeat(count) {
                    val down = SystemClock.uptimeMillis()
                    for (action in intArrayOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                        val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action,
                            bounds.left + xFraction * bounds.width(), bounds.exactCenterY(), 0)
                        event.source = InputDevice.SOURCE_TOUCHSCREEN
                        check(test.uiAutomation.injectInputEvent(event, false))
                        event.recycle()
                        Thread.sleep(65)
                    }
                }
            }
            val close = find("close reader overlay") { it.contentDescription == I18n.t("floating.close") }
            if (withPreview) {
                val button = find("preview button") { it.contentDescription == I18n.t("floating.preview") }
                val image = find("inline picture") { it is TextView && it.imageAt(it.height / 2f) != null }
                capture(image, "Android-illustrated")
                val page = (image as TextView).imageAt(image.height / 2f)!!
                fun checkSamePage() {
                    find("original picture after preview") {
                        it === image && page.sameAs(image.imageAt(image.height / 2f))
                    }
                }
                tap(button)
                val large = find("enlarged picture") { it is FloatingImagePreview }
                check(rect(large).height() > rect(image).height())
                capture(large, "Android-picture-preview")
                tap(find("zoom in") { it.contentDescription == I18n.t("floating.zoom_in") })
                find("increased scale") { it is TextView && it.text.toString() == "150%" }
                tap(find("zoom out") { it.contentDescription == I18n.t("floating.zoom_out") })
                find("original scale") { it is TextView && it.text.toString() == "100%" }
                tap(large, 2)
                awaitDismissed(large)
                checkSamePage()
                tap(image, 2)
                val reopened = find("double tap preview") { it is FloatingImagePreview }
                tap(find("close preview") { it.rootView === reopened.rootView && it.contentDescription == I18n.t("common.close") })
                awaitDismissed(reopened)
                checkSamePage()
            } else {
                val text = find("reader text") { it is TextView && it.rootView === close.rootView && it.lineCount > 1 }
                val first = (text as TextView).text.toString()
                tap(text, xFraction = 0.8f)
                find("turned text page") { it === text && text.text.toString() != first }
            }

            // The overlay has a separate close button. Its host is still in
            // the background when the full reader first restores its page.
            lateinit var vm: ReaderViewModel
            fun position() = ReaderLocation(vm.currentChapter, vm.currentBlock, vm.currentCharOffset)
            lateinit var before: ReaderLocation
            test.runOnMainSync {
                vm = ViewModelProvider(host)[ReaderViewModel::class.java]
                before = position()
            }
            check(before.chapter == chapter && vm.settings.layout.pageAnimation == "Realistic")
            if (!withPreview) check(before.block > 0 || before.charOffset > 0)
            tap(close)
            awaitDismissed(close)
            test.waitForIdleSync()
            context.startActivity(Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
            var restored = false
            for (attempt in 1..100) {
                test.runOnMainSync {
                    restored = host.lifecycle.currentState == Lifecycle.State.RESUMED &&
                        vm.currentPageLabel.isNotBlank() && !vm.isLoading && position() == before
                }
                if (restored) break
                Thread.sleep(60)
            }
            check(restored) { "Failed to restore $before after closing overlay, at ${position()}" }
            test.waitForIdleSync()
            check(position() == before) { "Position changed after resuming" }
        }
        test.finish(if (result.isSuccess) Activity.RESULT_OK else Activity.RESULT_CANCELED,
            Bundle().apply { putString(if (withPreview) "preview" else "close", result.exceptionOrNull()?.stackTraceToString() ?: "passed") })
    }
}
