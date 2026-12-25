package com.zhongbai233.epub.reader.ui.library

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.clearAndSetSemantics
import com.zhongbai233.epub.reader.BookExportDialog
import com.zhongbai233.epub.reader.rememberReaderExports
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel

@Stable
internal class LibraryNavigation(sync: Boolean) {
    var syncTab by mutableStateOf(sync)
    var settingsVisible by mutableStateOf(false)
    var query by mutableStateOf("")
    var searching by mutableStateOf(false)

    companion object {
        val saver = androidx.compose.runtime.saveable.listSaver<LibraryNavigation, Any>(
            save = { listOf(it.syncTab, it.settingsVisible, it.query, it.searching) },
            restore = {
                LibraryNavigation(it[0] as Boolean).apply {
                    settingsVisible = it[1] as Boolean
                    query = it[2] as String
                    searching = it[3] as Boolean
                }
            },
        )
    }
}

@Composable
internal fun LibraryHost(
    vm: ReaderViewModel, motion: BookPresentation, reducedMotion: Boolean, nav: LibraryNavigation,
) {
    val book = vm.currentBook
    val exports = rememberReaderExports(vm)
    BookExportDialog(exports)
    // SAF 文件选择器：支持一次选择多本 EPUB。单个 TXT 仍走 TXT 导入流程。
    val filePicker =
        rememberLauncherForActivityResult(
            contract = ActivityResultContracts.OpenMultipleDocuments()
        ) { uris: List<Uri> ->
            if (uris.isNotEmpty()) {
                vm.importBooksFromUris(uris)
            }
        }

    Box(Modifier.fillMaxSize().graphicsLayer { alpha=if(book==null || motion.showShelf) 1f else 0f }.then(if(book!=null) Modifier.clearAndSetSemantics { } else Modifier)) {
        Box(Modifier.fillMaxSize().then(if (nav.settingsVisible) Modifier.clearAndSetSemantics { } else Modifier)) {
            // ---- 书库界面 ----
            if (nav.syncTab) {
                SyncScreen(vm, onLibrary = { nav.syncTab = false }, onSearch = { nav.syncTab = false; nav.searching = true })
            } else {
                LibraryScreen(
                    classification = vm.classification, categoriesBusy = vm.categoriesBusy, categoriesError = vm.categoriesError, onCategoryAction = vm::categoriesAction,
                    active = book == null && !motion.active && !nav.settingsVisible,
                    query = nav.query, searchActive = nav.searching,
                    onQueryChange = { nav.query = it }, onSearchActiveChange = { nav.searching = it },
                    shelfOrder = motion.shelfOrder,
                    shelfRevision = motion.shelfRevision,
                    promotedUri = motion.sourceUri,
                    reduceShelfMotion = reducedMotion,
                    syncing = vm.github.running,
                    syncMeter = vm.github.meter,
                    archivedBooks = vm.archivedBooks,
                    onArchiveAction = vm::archiveAction,
                    onCoverBounds = { uri, rect ->
                        if(rect.width>0 && rect.height>0) motion.covers[uri]=rect else motion.covers.remove(uri)
                        vm.libraryRenderObserver?.coverBounds(uri, rect)
                    },
                    onOpenSync = { nav.syncTab = true },
                    onOpenStatistics = { vm.openStatistics(false) },
                    books = vm.books,
                    coverCache = vm.coverCache,
                    shareModel = vm.bookSharing,
                    githubToken = vm.github.token,
                    githubAuthorized = vm.github.repoAuthorized,
                    onGithubLogin = { nav.syncTab = true; vm.github.startLogin(privateSync = true, enableAfterLogin = false) },
                    onReceiveBooks = { vm.bookSharing.resetReceiver(); vm.receivingSharedBooks = true },
                    onRenameBook = { uri, title -> vm.renameBook(uri, title) },
                    exportingBooks = exports.busy,
                    onExportBooks = exports::chooseBooks,
                    onRequestCover = { uri -> vm.requestCover(uri) },
                    onOpenFilePicker = {
                        filePicker.launch(
                            arrayOf("application/epub+zip", "application/epub", "*/*")
                        )
                    },
                    onOpenBook = { uri, chapter ->
                        motion.open(uri,reducedMotion) { vm.openFromPath(uri, chapter) }
                    },
                    onRemoveBook = { uri ->
                        vm.removeBookByUri(uri)
                    },
                    onRefreshLibrary = {
                        vm.refreshLibrary().join()
                    },
                    onOpenSettings = { nav.settingsVisible = true },
                )
            }
        }
        if (nav.settingsVisible) {
            LibrarySettingsScreen(vm, onDismiss = { nav.settingsVisible = false })
        }

        // ── TXT 导入对话框 ──
        TxtImportDialog(
            show = vm.textImport.visible,
            title = vm.textImport.title,
            author = vm.textImport.author,
            customRegex = vm.textImport.regex,
            useHeuristic = vm.textImport.heuristic,
            previews = vm.textImport.previews,
            headingCount=vm.textImport.headingCount,chapterCount=vm.textImport.chapterCount,analyzing=vm.textImport.analyzing, excluded=vm.textImport.excluded, sourceQuery=vm.textImport.query, sourceHits=vm.textImport.hits,
            onHeading=vm.textImport::setHeading,onQuery={vm.textImport.query=it},onSearch=vm.textImport::search,onAdd=vm.textImport::addHeading,
            converting = vm.textImport.converting,
            error = vm.textImport.error,
            onTitleChange = { vm.textImport.title = it },
            onAuthorChange = { vm.textImport.author = it },
            onRegexChange = { vm.textImport.setRule(regex=it) },
            onHeuristicChange = { vm.textImport.setRule(heuristic=it) },
            onRefreshPreview = { vm.textImport.refresh() },
            onConvert = { vm.textImport.convert() },
            onDismiss = { vm.textImport.dismiss() },
        )
    }
}
