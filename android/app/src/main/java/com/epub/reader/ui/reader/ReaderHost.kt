package com.zhongbai233.epub.reader.ui.reader

import androidx.activity.compose.BackHandler
import androidx.compose.material3.*
import androidx.compose.runtime.*
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.rememberReaderExports
import com.zhongbai233.epub.reader.ui.library.BookPresentation
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel
import kotlinx.coroutines.launch

@Composable
internal fun ReaderHost(
    vm: ReaderViewModel,
    book: EpubBook,
    motion: BookPresentation,
    drawerState: DrawerState,
    floating: FloatingReader,
    syncDialogVisible: Boolean,
    openSync: () -> Unit,
    closeReader: () -> Unit,
) {
    val settings = vm.settings
    val scope = rememberCoroutineScope()
    // This host exists only while the full-screen reader is mounted.
    DisposableEffect(vm) { onDispose { vm.showReadingPage(false) } }
    val covered = vm.isLoading || vm.textImport.visible || motion.active || drawerState.isOpen || drawerState.isAnimationRunning ||
        vm.showStatistics || vm.showSearch || vm.annotations.panelVisible || vm.contribution.visible ||
        vm.showReviewPanel || syncDialogVisible || floating.menu || vm.receivingSharedBooks ||
        vm.errorMessage != null || (vm.showUpdateDialog && vm.updateInfo != null)

    ModalNavigationDrawer(
        drawerState = drawerState,
        gesturesEnabled = drawerState.isOpen,
        drawerContent = {
            ModalDrawerSheet {
                TocDrawerContent(
                    toc = book.toc,
                    currentChapter = vm.currentChapter,
                    language = settings.readerLanguage,
                    onSelectChapter = { idx ->
                        vm.goToChapter(idx)
                        scope.launch { drawerState.close() }
                    },
                    onClose = {
                        scope.launch { drawerState.close() }
                    },
                )
            }
        },
    ) {
        val menu = ReaderMenuActions(
            back = closeReader,
            toc = { scope.launch { drawerState.open() } },
            search = { vm.showSearch = true },
            statistics = { vm.openStatistics(true) },
            sync = { if (vm.github.enabled) vm.github.syncNow() else openSync() },
            floating = { floating.presentation = it; floating.menu = true },
            contribute = vm.contribution::prepare,
            returnToPrevious = vm::goBackChapter,
        )
        ReaderScreen(
            book = book, progress = vm.progress, settings = settings, annotations = vm.annotations,
            speech = vm.speech, corrections = vm.corrections, menu = menu,
            onChapterChange = { vm.goToChapter(it, remember = false) },
            onJumpToChapter = { vm.goToChapter(it) },
            syncingProgress = vm.github.running,
            hostCovered = covered, onPageVisibilityChange = vm::showReadingPage,
            reviewChapterIndices = vm.reviewChapterIndices,
            onOpenReviewPanel = vm::openReviewPanel,
            onInitialLayout = { motion.ready = true },
            onSelectionObserved = vm.readerSelectionObserver,
        )
        ReaderSheets(vm, book, syncDialogVisible, openSync)
    }
}

@Composable
private fun ReaderSheets(vm: ReaderViewModel, book: EpubBook, syncDialogVisible: Boolean, openSync: () -> Unit) {
    val annotations = vm.annotations
    val contribution = vm.contribution
    val exports = rememberReaderExports(vm)
    // 段评面板返回键拦截
    BackHandler(enabled = vm.showReviewPanel) {
        vm.closeReviewPanel()
    }

    // 段评面板
    if (vm.showReviewPanel && vm.reviewPanelChapter != null) {
        val reviewCh = vm.reviewPanelChapter?.let { book.chapters.getOrNull(it) }
        if (reviewCh != null) {
            ReviewPanel(
                chapterTitle = reviewCh.title,
                blocks = reviewCh.blocks,
                anchorId = vm.reviewPanelAnchor,
                fontSize = vm.settings.layout.fontSize,
                showAll = vm.reviewPanelShowAll,
                onShowAllChanged = { vm.reviewPanelShowAll = it },
                onDismiss = { vm.closeReviewPanel() },
            )
        }
    }

    // 标注面板
    if (annotations.panelVisible) {
        AnnotationsSheet(
            loadDetails = annotations::details,
            exporting = exports.busy,
            onExport = exports::annotations,
            bookmarks = annotations.config?.bookmarks ?: emptyList(),
            highlights = annotations.config?.highlights ?: emptyList(),
            notes = annotations.config?.notes ?: emptyList(),
            concurrentNotes = annotations.config?.concurrentNotes ?: emptySet(),
            corrections = annotations.config?.corrections ?: emptyList(),
            chapters = book.chapterTitles,
            onNavigateToChapter = { ch, block, offset ->
                vm.goToPosition(ch, block, offset, scalarOffset = true)
                annotations.panelVisible = false
            },
            onRemoveBookmark = { chapter ->
                annotations.removeBookmark(chapter)
            },
            onRemoveHighlight = { hlId -> annotations.removeHighlight(hlId) },
            onEditNote = {hlId,content,original,completed->annotations.saveNote(hlId,content,original,completed)},
            onDismiss = { annotations.panelVisible = false },
        )
    }

    SearchDialog(
        visible = vm.showSearch,
        query = vm.search.query,
        results = vm.search.results,
        failed = vm.search.failed,
        onQueryChange = vm.search::reset,
        onSearch = vm::performSearch,
        onResultClick = { result ->
            vm.goToPosition(result.chapterIndex, result.blockIndex, result.charOffset, scalarOffset = true)
            vm.showSearch = false
        },
        onDismiss = { vm.showSearch = false },
    )

    ContributeDialog(
        show = contribution.visible && !syncDialogVisible,
        sampleCount = contribution.count,
        samples = contribution.samples,
        onSamplesChange=contribution::edit,
        githubUsername = vm.github.username,
        inProgress = contribution.inProgress,
        status = contribution.status,
        prUrl = contribution.prUrl,
        onPrepare = contribution::prepare,
        onLogin = { openSync() },
        onSubmit = { contribution.submit(vm.github.token, vm.github.username) },
        onDismiss = contribution::dismiss,
    )
}
