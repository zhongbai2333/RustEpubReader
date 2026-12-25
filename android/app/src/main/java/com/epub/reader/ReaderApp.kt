package com.zhongbai233.epub.reader

import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.zIndex
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.ui.library.BookPresentation
import com.zhongbai233.epub.reader.ui.library.BookPresentationOverlay
import com.zhongbai233.epub.reader.ui.library.LibraryHost
import com.zhongbai233.epub.reader.ui.library.LibraryNavigation
import com.zhongbai233.epub.reader.ui.reader.MultiPlatformSyncDialog
import com.zhongbai233.epub.reader.ui.reader.ReaderHost
import com.zhongbai233.epub.reader.ui.reader.ReadingStatsSheet
import com.zhongbai233.epub.reader.ui.reader.rememberFloatingReader
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReaderApp(vm: ReaderViewModel, shareLink: String? = null, consumeShareLink: () -> Unit = {}) {
    // 读取 I18n.version 以确保语言切换时触发重组
    @Suppress("UNUSED_VARIABLE") val langVersion = I18n.version
    val scope = rememberCoroutineScope()
    val context = LocalContext.current as ComponentActivity
    val bookMotion = remember { BookPresentation(scope) }
    val settings = vm.settings
    val annotations = vm.annotations
    val contribution = vm.contribution
    val reducedMotion = !android.animation.ValueAnimator.areAnimatorsEnabled()
    fun closeReader(after: () -> Unit = {}) {
        vm.cancelPendingBookOpen()
        bookMotion.close(reducedMotion, { vm.closeBook() }, after)
    }
    LaunchedEffect(shareLink) {
        if (shareLink != null) {
            val receive = { vm.bookSharing.cancel(); vm.receivingSharedBooks = true; vm.bookSharing.receive(shareLink) }
            if (vm.currentBook != null) closeReader(receive) else receive()
            consumeShareLink()
        }
    }
    LaunchedEffect(vm.isLoading, vm.currentBook, vm.errorMessage) {
        if (bookMotion.active && !bookMotion.closing && !vm.isLoading && vm.currentBook == null && vm.errorMessage != null) {
            closeReader()
        }
    }

    val drawerState = rememberDrawerState(DrawerValue.Closed)
    val library = rememberSaveable(saver = LibraryNavigation.saver) {
        LibraryNavigation(BuildConfig.DEBUG && context.intent.getBooleanExtra("github_login_preview", false))
    }
    LaunchedEffect(library.syncTab) {
        if (library.syncTab) bookMotion.shelfOrder.reset()
    }
    var showMultiPlatformSyncDialog by remember { mutableStateOf(false) }
    AppLifecycle(vm)
    val floating = rememberFloatingReader(context, vm)
    if (BuildConfig.DEBUG && context.packageName == "local.reader.floating") {
        LaunchedEffect(floating, vm.isLoading) {
            if (!vm.isLoading && vm.currentBook != null &&
                context.intent.getBooleanExtra("floating_preview", false) &&
                context.intent.getBooleanExtra("preview_overlay", false) &&
                android.provider.Settings.canDrawOverlays(context)) {
                context.intent.removeExtra("preview_overlay")
                floating.open()
            }
        }
    }
    if (floating.active) {
        BackHandler { floating.close() }
        return
    }
    if (showMultiPlatformSyncDialog) {
        MultiPlatformSyncDialog(vm, onDismiss = { showMultiPlatformSyncDialog = false })
    }
    if (vm.receivingSharedBooks) com.zhongbai233.epub.reader.ui.library.BookShareReceiver(vm.bookSharing) { vm.receivingSharedBooks = false }

    val currentBook = vm.currentBook
    val readerPaper = Color(settings.readingAppearance.style.variant(settings.readingDark).paper)
    val paperCoversBars = if (bookMotion.active) bookMotion.expansion.value >= 0.985f else currentBook != null
    SystemBarAppearance(context, settings.isDarkMode, readerPaper, paperCoversBars, currentBook == null && !bookMotion.active)
    if (vm.showStatistics) ReadingStatsSheet(
        currentBook != null, vm.statisticsCurrentBook,
        load = { vm.loadStatistics(it) },
        onDismiss = { vm.showStatistics = false },
        onSyncSettings = {
            vm.showStatistics = false
            closeReader { library.syncTab = true }
        },
    )

    // Derive enablement and the action from one priority order.
    val back: (() -> Unit)? = when {
        vm.showStatistics -> { { vm.showStatistics = false } }
        vm.textImport.visible -> vm.textImport::dismiss
        library.syncTab && currentBook == null -> { { library.syncTab = false } }
        contribution.visible -> contribution::dismiss
        annotations.panelVisible -> { { annotations.panelVisible = false } }
        vm.showSearch -> { { vm.showSearch = false } }
        drawerState.isOpen -> { { scope.launch { drawerState.close() } } }
        currentBook != null || bookMotion.active -> { { closeReader() } }
        library.settingsVisible -> { { library.settingsVisible = false } }
        else -> null
    }
    BackHandler(enabled = back != null) { back?.invoke() }
    AppAlerts(vm)

    // 主内容 + 加载遮罩叠加
    Box(Modifier.fillMaxSize().pointerInput(vm) {
        awaitPointerEventScope {
            while (true) {
                val event = awaitPointerEvent()
                if (event.changes.any { it.pressed || it.previousPressed }) vm.activityTracker.touch()
            }
        }
    }) {
        // 主内容（加载完成后显示）
        if (!vm.isLoading || bookMotion.active) {
            LibraryHost(vm, bookMotion, reducedMotion, library)
            if (currentBook != null && (!bookMotion.active || bookMotion.mountReader)) {
                Box(Modifier.fillMaxSize().zIndex(1f).graphicsLayer {
                    alpha = if (bookMotion.active && bookMotion.showShelf) 0f else 1f
                }) {
                    ReaderHost(
                        vm, currentBook, bookMotion, drawerState, floating,
                        showMultiPlatformSyncDialog, openSync = { showMultiPlatformSyncDialog = true },
                        closeReader = { closeReader() },
                    )
                }
            }
        }
        if (bookMotion.active) Box(Modifier.fillMaxSize().zIndex(3f)) {
            BookPresentationOverlay(bookMotion, readerPaper)
        }
        ImportProgress(vm, vm.isLoading && !bookMotion.active)
    }
}
