package com.zhongbai233.epub.reader.ui.reader

import android.app.Activity
import androidx.compose.animation.*
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.viewmodel.ReaderAnnotations
import com.zhongbai233.epub.reader.viewmodel.ReaderSettings
import com.zhongbai233.epub.reader.viewmodel.ReaderSpeech
import kotlinx.coroutines.delay

internal class ReaderMenuActions(
    val back: () -> Unit,
    val toc: () -> Unit,
    val search: () -> Unit,
    val statistics: () -> Unit,
    val sync: () -> Unit,
    val floating: ((Int) -> NativePresentation) -> Unit,
    val contribute: () -> Unit,
    val returnToPrevious: () -> Unit,
)

internal enum class ReaderPreferencePanel { Display, Correction, Speech }

@Stable
internal class ReaderControls {
    var visible by mutableStateOf(false)
    var menuOpen by mutableStateOf(false)
    var interaction by mutableLongStateOf(0L)
    var touching by mutableStateOf(false)
    var panel by mutableStateOf<ReaderPreferencePanel?>(null)
    var introducing by mutableStateOf(false)
    val settingsVisible get() = panel != null && panel != ReaderPreferencePanel.Speech

    fun covered(hostCovered: Boolean, selecting: Boolean, dialog: ReaderDialog?, correcting: Boolean): Boolean =
        hostCovered || selecting || dialog != null || correcting || menuOpen || panel != null || introducing

    fun toggle() { if (!settingsVisible) visible = !visible }

    companion object {
        val saver = androidx.compose.runtime.saveable.listSaver<ReaderControls, Any>(
            save = { listOf(it.panel?.name.orEmpty(), it.introducing) },
            restore = { values ->
                ReaderControls().apply {
                    panel = ReaderPreferencePanel.entries.firstOrNull { it.name == values[0] }
                    introducing = values[1] as Boolean
                    visible = settingsVisible
                }
            },
        )
    }
}

@Composable
internal fun ReaderControls.Effects(
    firstContentVisible: Boolean, introductionRequested: Boolean, onIntroductionShown: () -> Unit,
    covered: Boolean, onPageVisibilityChange: (Boolean) -> Unit,
) {
    val showControls = visible
    // 沉浸式模式: 隐藏/显示系统栏
    val view = LocalView.current
    LaunchedEffect(showControls) {
        val window = (view.context as? Activity)?.window ?: return@LaunchedEffect
        val controller = WindowCompat.getInsetsController(window, view)
        if (!showControls) {
            controller.hide(WindowInsetsCompat.Type.systemBars())
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        } else {
            controller.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    val lifecycleState by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val introForeground = lifecycleState.isAtLeast(Lifecycle.State.RESUMED)
    val canIntroduce = introductionRequested && firstContentVisible && introForeground && !covered
    LaunchedEffect(canIntroduce) {
        if (canIntroduce) {
            visible = false
            introducing = true
        }
    }
    if (introducing) ReaderIntroductionSheet(
        onShown = onIntroductionShown,
        onDismiss = { introducing = false; visible = true },
    )
    SideEffect { onPageVisibilityChange(firstContentVisible && !introductionRequested && !covered) }
    val keepVisible = covered || touching
    LaunchedEffect(visible, interaction, keepVisible) {
        if (visible && !keepVisible) {
            delay(4_000)
            visible = false
        }
    }
}

@Composable
@OptIn(ExperimentalLayoutApi::class)
internal fun BoxScope.ReaderToolbars(
    controls: ReaderControls, menu: ReaderMenuActions, settings: ReaderSettings,
    speech: ReaderSpeech, publication: ReaderPublication, annotations: ReaderAnnotations,
    book: EpubBook, currentChapter: Int, chapter: Chapter?, returnPoint: ReaderReturnPoint?,
    navigationPulse: Int, syncingProgress: Boolean,
) {
    val showControls = controls.visible
    val showTtsBar = speech.barVisible
    val density = LocalDensity.current
    var ttsBarHeight by remember { mutableStateOf(80.dp) }
    val chapterProgress = (currentChapter + 1f) / book.chapters.size.coerceAtLeast(1)
    var returnExpanded by remember { mutableStateOf(false) }
    LaunchedEffect(navigationPulse) {
        returnExpanded = navigationPulse > 0
        if (returnExpanded) {
            delay(3_000)
            returnExpanded = false
        }
    }
    // 顶部控制栏 — 覆盖层 + 动画
    AnimatedVisibility(
        visible = showControls,
        enter = fadeIn(tween(180, easing = FastOutSlowInEasing)),
        exit = fadeOut(tween(140)),
        modifier = Modifier.align(Alignment.TopCenter),
    ) {
        ReaderTopBar(
            title = book.title,
            chapterTitle = chapter?.title,
            currentChapter = currentChapter,
            totalChapters = book.chapters.size,

            isBookmarked = annotations.bookmarked(currentChapter),
            onNavigateBack = menu.back,

            onToggleBookmark = { annotations.toggleBookmark(currentChapter) },
        )
    }

    // TTS 控制栏
    AnimatedVisibility(
        visible = showTtsBar,
        enter = slideInVertically { it } + fadeIn(),
        exit = slideOutVertically { it } + fadeOut(),
        modifier =
            Modifier.align(Alignment.BottomCenter)
                .padding(bottom = if (showControls) 104.dp else 48.dp),
    ) {
        TtsControlBar(
            playing = speech.player.playing.collectAsState().value,
            paused = speech.player.paused.collectAsState().value,
            status = speech.player.status.collectAsState().value,
            currentBlockIndex = speech.player.currentBlock.collectAsState().value,
            onPlay = { speech.play() },
            onPause = speech.player::pause,
            onResume = speech.player::resume,
            onStop = speech.player::stop,
            onClose = speech::closeBar,
            onSettings = { controls.panel = ReaderPreferencePanel.Speech },
            modifier = Modifier.onSizeChanged { ttsBarHeight = with(density) { it.height.toDp() } },
        )
    }

    // 底部控制栏 — 覆盖层 + 动画
    AnimatedVisibility(
        visible = showControls,
        enter = fadeIn(tween(180, easing = FastOutSlowInEasing)),
        exit = fadeOut(tween(140)),
        modifier = Modifier.align(Alignment.BottomCenter),
    ) {
        ReaderBottomBar(
            menuOpen = controls.menuOpen,
            bottomInset = if (showTtsBar) ttsBarHeight + 104.dp else 0.dp,
            onMenuOpenChange = { controls.menuOpen = it; if (it) controls.visible = true },
            progressLabel = "${currentChapter + 1} / ${book.chapters.size} · ${(chapterProgress.coerceIn(0f, 1f) * 100).toInt()}%",
            showProgress = !settings.showImmersiveStatus && returnPoint == null,
            readerNight = settings.readingDark,
            onToggleDayNight = settings::toggleReaderDayNight,
            onToggleToc = menu.toc,
            onShowAnnotations = { annotations.panelVisible = true },
            onToggleTts = { speech.play() },
            onFloating = { menu.floating(publication.snapshot()) },
            onOpenCorrection = { controls.panel = ReaderPreferencePanel.Correction },
            onToggleSearch = menu.search,
            onShowStatistics = menu.statistics,
            onOpenSettings = { controls.panel = ReaderPreferencePanel.Display },
            onSyncProgress = menu.sync, syncingProgress = syncingProgress,
        )
    }
    AnimatedVisibility(visible = returnPoint != null && (showControls || returnExpanded),
        enter = fadeIn(tween(180)), exit = fadeOut(tween(140)),
        modifier = Modifier.align(Alignment.BottomStart).windowInsetsPadding(WindowInsets.navigationBarsIgnoringVisibility)
            .padding(start = 16.dp, bottom = if (showTtsBar) ttsBarHeight + 120.dp else 16.dp)) {
        returnPoint?.let { point ->
            ReaderReturnButton(point, returnExpanded, menu.returnToPrevious)
        }
    }
}
