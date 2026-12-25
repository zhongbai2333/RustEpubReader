package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalTextToolbar
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import coil.compose.AsyncImage
import com.zhongbai233.epub.reader.csc.CscBlockCorrection
import com.zhongbai233.epub.reader.csc.reviewedCorrections
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.ui.theme.ReaderGeometry
import com.zhongbai233.epub.reader.viewmodel.ReaderAnnotations
import com.zhongbai233.epub.reader.viewmodel.ReaderCorrections
import com.zhongbai233.epub.reader.viewmodel.ReaderSettings
import com.zhongbai233.epub.reader.viewmodel.ReadingProgress
import com.zhongbai233.epub.reader.viewmodel.ReaderSpeech
import java.text.SimpleDateFormat
import java.util.Date
import kotlinx.coroutines.delay

@Composable
internal fun ReaderScreen(
    book: EpubBook,
    progress: ReadingProgress,
    settings: ReaderSettings,
    speech: ReaderSpeech,
    annotations: ReaderAnnotations,
    corrections: ReaderCorrections,
    menu: ReaderMenuActions,
    onChapterChange: (Int) -> Unit,
    onJumpToChapter: (Int) -> Unit,
    syncingProgress: Boolean,
    hostCovered: Boolean,
    onPageVisibilityChange: (Boolean) -> Unit,
    reviewChapterIndices: Set<Int>,
    onOpenReviewPanel: (Int, String?) -> Unit,
    onInitialLayout: () -> Unit,
    onSelectionObserved: ReaderSelectionObserver?,
) {
    @Suppress("UNUSED_VARIABLE") val languageRevision = I18n.version
    val bookPath = progress.uri.orEmpty()
    val (currentChapter, currentBlock, currentCharOffset) = progress.location
    val navigationPulse = progress.navigationPulse
    var dialog by remember(bookPath, currentChapter) { mutableStateOf<ReaderDialog?>(null) }
    val publication = rememberPublication(bookPath)
    val displayBook = publication.styledBook(book, currentChapter)
    val presentations = publication.presentations
    val onLinkClick = publication.linkHandler(
        bookPath, book, currentChapter, reviewChapterIndices, onOpenReviewPanel, onJumpToChapter,
        showNote = { dialog = ReaderDialog.Footnote(it) },
    )
    val appearance = rememberReaderAppearance(settings)
    val scrollMode = settings.layout.scroll
    val pageAnimation = settings.layout.pageAnimation
    val startAtLastPageRef = remember(bookPath) { booleanArrayOf(false) }
    val controls = rememberSaveable(bookPath, saver = ReaderControls.saver) { ReaderControls() }
    val focus = androidx.compose.ui.platform.LocalFocusManager.current
    val selection = remember(bookPath, focus) { ReaderSelection(focus) }
    val blockLayoutRegistry = selection.blockLayoutRegistry
    val textSelection = selection.textSelection
    val handleTextTapped: () -> Unit = {
        if (selection.textSelection != null) selection.clearSelectionUi()
        else {
            selection.hideSelectionMenu()
            controls.toggle()
        }
    }
    if (onSelectionObserved != null) SideEffect {
        onSelectionObserved(blockLayoutRegistry, textSelection, textSelection?.let(selection::getSelectedText).orEmpty())
    }
    LaunchedEffect(selection, currentChapter, scrollMode, pageAnimation) { selection.clearSelectionUi() }

    var firstContentVisible by remember(bookPath) { mutableStateOf(false) }
    var initialLayout by remember(bookPath) { mutableStateOf(false) }
    var contentPrepared by remember(bookPath,currentChapter,scrollMode,presentations[currentChapter],navigationPulse) { mutableStateOf(false) }
    val initialReadyCallback by rememberUpdatedState(onInitialLayout)
    LaunchedEffect(initialLayout, contentPrepared, presentations.containsKey(currentChapter)) {
        if (initialLayout && (book.chapters.isEmpty() || (currentChapter in presentations && contentPrepared))) {
            withFrameNanos { }
            withFrameNanos { }
            firstContentVisible = true
            initialReadyCallback()
        }
    }
    val chapter = displayBook.chapters.getOrNull(currentChapter)
    val cscMode = corrections.mode
    val cscCorrections = corrections.suggestions
    val savedCorrections = annotations.config?.corrections.orEmpty()
    val cscBlockCorrections = remember(cscCorrections, savedCorrections) {
        reviewedCorrections(cscCorrections, savedCorrections)
    }
    var cscPopupCorrection by remember(bookPath, currentChapter, cscMode) { mutableStateOf<CscBlockCorrection?>(null) }
    var cscPopupPosition by remember { mutableStateOf(Offset.Zero) }
    val showCorrection: (CscBlockCorrection, Offset) -> Unit = { correction, position ->
        val root = selection.rootLayoutCoords
        val source = blockLayoutRegistry[correction.blockIndex]?.coordinates
        cscPopupPosition = if (root?.isAttached == true && source?.isAttached == true) {
            root.localPositionOf(source, position)
        } else position
        cscPopupCorrection = correction
    }
    val covered = controls.covered(
        hostCovered, selection.selectionMenuVisible || textSelection != null, dialog, cscPopupCorrection != null,
    )
    controls.Effects(
        firstContentVisible, !settings.readerIntroductionSeen, settings::markReaderIntroductionShown,
        covered, onPageVisibilityChange,
    )
    val ttsCurrentBlock by speech.player.currentBlock.collectAsState()
    val highlights = annotations.config?.highlights.orEmpty()
    val showImmersiveStatus = settings.showImmersiveStatus
    val batteryPercent = if (showImmersiveStatus) LocalView.current.context.batteryPercentOrNull() else null
    fun immersiveStatusText() = SimpleDateFormat("HH:mm", I18n.locale).format(Date())

    CompositionLocalProvider(LocalTextToolbar provides selection.customTextToolbar) {
        Box(
            modifier =
                Modifier.fillMaxSize()
                    .background(appearance.paper)
                    .onGloballyPositioned { selection.rootLayoutCoords = it; initialLayout = true }
                    .pointerInput(Unit) {
                        // Observe without consuming: page turns, selection and buttons
                        // retain their own gesture handling. Never hide mid-gesture.
                        awaitPointerEventScope {
                            while (true) {
                                val event = awaitPointerEvent(PointerEventPass.Initial)
                                controls.touching = event.changes.any { it.pressed }
                                if (event.changes.any { it.pressed != it.previousPressed }) {
                                    controls.interaction++
                                }
                            }
                        }
                    }
                    .pointerInput(selection, textSelection) {
                        detectTapGestures {
                            if (textSelection != null) {
                                selection.clearSelectionUi()
                            }
                        }
                    }
        ) {
            // Keep the previous native paper until the target layout and images are ready.
            ReaderJumpSurface(navigationPulse, contentPrepared && presentations.containsKey(currentChapter), pageAnimation != "None", appearance.paper) {
                Crossfade(targetState = appearance.image,
                    animationSpec = tween(com.zhongbai233.epub.reader.ui.theme.APPEARANCE_TRANSITION_MILLIS),
                    modifier = Modifier.fillMaxSize(), label = "reader background image") { uri ->
                    if (!uri.isNullOrBlank()) AsyncImage(
                        model = uri,
                        contentDescription = I18n.t("reader.bg_image_desc"),
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.Crop,
                        alpha = appearance.alpha,
                    )
                }

                var bookmarkSnackText by remember { mutableStateOf<String?>(null) }

                // Snackbar 显示
                LaunchedEffect(bookmarkSnackText) {
                    if (bookmarkSnackText != null) {
                        delay(1200)
                        bookmarkSnackText = null
                    }
                }

                // 内容层 — 全屏
                if (chapter == null) {
                    Box(
                        modifier = Modifier.fillMaxSize(),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(I18n.t("reader.no_content"), color = appearance.ink)
                    }
                } else if (!presentations.containsKey(currentChapter) && !firstContentVisible) {
                    Box(Modifier.fillMaxSize().background(appearance.paper))
                } else if (scrollMode) {
                    // 滚动模式: 点击任意处切换控制栏 + 下拉书签
                    Box(
                        modifier =
                            Modifier.fillMaxSize()
                                .pointerInput(Unit) {
                                    detectTapGestures {
                                        if (!controls.settingsVisible && cscPopupCorrection == null) {
                                            controls.toggle()
                                        }
                                    }
                                }
                                .pointerInput(selection) {
                                    detectDragGesturesAfterLongPress(
                                        onDragStart = selection::startDrag,
                                        onDrag = { change, _ ->
                                            selection.drag(change.position)
                                            change.consume()
                                        },
                                        onDragEnd = selection::endDrag,
                                        onDragCancel = selection::clearSelectionUi,
                                    )
                                }
                    ) {
                        ScrollModeContent(
                            onPageLabel = { progress.pageLabel = it },
                            onContentPrepared = { contentPrepared=true },
                            chapter = chapter,
                            allChapters = displayBook.chapters,
                            initialChapter = currentChapter,
                            onChapterVisible = { visibleChapter ->
                                if (visibleChapter != currentChapter) {
                                    onChapterChange(visibleChapter)
                                }
                            },
                            fontSize = settings.layout.fontSize,
                            textColor = appearance.ink,
                            linkColor = appearance.link,
                            bgColor = appearance.paper,
                            fontFamily = appearance.fontFamily,
                            onLinkClick = onLinkClick,
                            onTextTapped = handleTextTapped,
                            onOverscrollDown = {
                                annotations.toggleBookmark(currentChapter)
                                bookmarkSnackText =
                                    if (!annotations.bookmarked(currentChapter)) I18n.t("annotations.bookmark_added")
                                    else I18n.t("annotations.bookmark_removed")
                            },
                            lineSpacing = settings.layout.lineSpacing,
                            paraSpacing = settings.layout.paraSpacing,
                            textIndent = settings.layout.textIndent,
                            titleFontScale = settings.layout.titleFontScale,
                            textSelection = textSelection,
                            onSelectionChange = { selection.textSelection = it },
                            blockLayoutRegistry = blockLayoutRegistry,
                            highlights = highlights,
                            cscBlockCorrections = cscBlockCorrections,
                            cscMode = cscMode,
                            ttsCurrentBlock = ttsCurrentBlock,
                            onCscCorrectionClick = showCorrection,
                            initialBlock = currentBlock,
                            initialCharOffset = currentCharOffset,
                            positionRevision = progress.positionRevision,
                            onPositionChange = progress::update,
                            latinFamily = appearance.latin,
                        )

                        // 书签下拉指示文字
                        AnimatedVisibility(
                            visible = bookmarkSnackText != null,
                            enter = fadeIn() + slideInVertically { -it },
                            exit = fadeOut() + slideOutVertically { -it },
                            modifier =
                                Modifier.align(Alignment.TopCenter).padding(top = 80.dp).zIndex(10f),
                        ) {
                            Surface(
                                color = MaterialTheme.colorScheme.inverseSurface,
                                shape = ReaderGeometry.Shape,
                                modifier = Modifier.padding(8.dp),
                            ) {
                                Text(
                                    bookmarkSnackText ?: "",
                                    color = MaterialTheme.colorScheme.inverseOnSurface,
                                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                                    fontSize = 14.sp,
                                )
                            }
                        }
                    }
                } else {
                    // 翻页模式: 左右点击翻页, 中间点击切换控制栏
                    PageModeContent(
                        forceSingleColumn = settings.layout.forceSingleColumn,
                        onContentPrepared = { contentPrepared=true },
                        chapter = chapter,
                        currentChapter = currentChapter,
                        totalChapters = book.chapters.size,
                        allChapters = displayBook.chapters,
                        fontSize = settings.layout.fontSize,
                        textColor = appearance.ink,
                        linkColor = appearance.link,
                        bgColor = appearance.paper,
                        fontFamily = appearance.fontFamily,
                        pageAnimation = pageAnimation,
                        controlsVisible = controls.visible,
                        settingsVisible = controls.settingsVisible,
                        immersiveStatusText =
                            if (showImmersiveStatus) immersiveStatusText() else null,
                        immersiveBatteryPercent = batteryPercent,
                        startAtLastPageRef = startAtLastPageRef,
                        onPrevChapter = {
                            selection.clearSelectionUi()
                            adjacentChapter(currentChapter, false, book.chapters.indices, reviewChapterIndices)?.let { previous ->
                                startAtLastPageRef[0] = true
                                onChapterChange(previous)
                            }
                        },
                        onNextChapter = {
                            selection.clearSelectionUi()
                            adjacentChapter(currentChapter, true, book.chapters.indices, reviewChapterIndices)?.let(onChapterChange)
                        },
                        onToggleControls = {
                            if (!controls.settingsVisible) {
                                controls.toggle()
                            }
                        },
                        onLinkClick = onLinkClick,
                        onTextTapped = handleTextTapped,
                        lineSpacing = settings.layout.lineSpacing,
                        paraSpacing = settings.layout.paraSpacing,
                        textIndent = settings.layout.textIndent,
                        titleFontScale = settings.layout.titleFontScale,
                        textSelection = textSelection,
                        onSelectionChange = { selection.textSelection = it },
                        blockLayoutRegistry = blockLayoutRegistry,
                        onSelectionDragStart = selection::startDrag,
                        onSelectionDrag = selection::drag,
                        onSelectionDragEnd = selection::endDrag,
                        onSelectionDragCancel = selection::clearSelectionUi,
                        highlights = highlights,
                        cscBlockCorrections = cscBlockCorrections,
                        cscMode = cscMode,
                        ttsCurrentBlock = ttsCurrentBlock,
                        onCscCorrectionClick = showCorrection,
                        initialBlock = currentBlock,
                        initialCharOffset = currentCharOffset,
                        positionRevision = progress.positionRevision,
                        onPositionChange = progress::update,
                        onPageLabel = { progress.pageLabel = it },
                        latinFamily = appearance.latin,
                    )
                }
            }

            if (scrollMode && showImmersiveStatus) {
                ImmersiveStatusBadge(immersiveStatusText(), batteryPercent, appearance.ink,
                    Modifier.align(Alignment.BottomStart).navigationBarsPadding().padding(start = 16.dp, bottom = 8.dp))
            }

            cscPopupCorrection?.let { correction ->
                CorrectionPopup(correction, cscPopupPosition, annotations::saveCorrection) { cscPopupCorrection = null }
            }
            ReaderToolbars(
                controls, menu, settings, speech, publication, annotations,
                book, currentChapter, chapter, progress.history.lastOrNull(), navigationPulse, syncingProgress,
            )
            val dismiss = { controls.panel = null }
            when (controls.panel) {
                null -> Unit
                ReaderPreferencePanel.Display -> ReaderSettingsSheet(settings, publication, appearance, dismiss)
                ReaderPreferencePanel.Correction -> ReaderCorrectionSheet(corrections, menu.contribute, dismiss)
                ReaderPreferencePanel.Speech -> TtsSettingsSheet(
                    voiceName = speech.voice, rate = speech.rate, volume = speech.volume,
                    onVoiceChange = speech::updateVoice, onRateChange = speech::updateRate,
                    onVolumeChange = speech::updateVolume, onDismiss = dismiss,
                )
            }
            selection.Overlay(currentChapter, settings, annotations, dialog) { dialog = it }
        }
    }
}
