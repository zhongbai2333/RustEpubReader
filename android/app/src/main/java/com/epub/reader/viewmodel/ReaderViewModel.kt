package com.zhongbai233.epub.reader.viewmodel

import android.app.Application
import android.net.Uri
import android.content.Context
import android.widget.Toast
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.BuildConfig
import com.zhongbai233.epub.reader.util.UpdateChecker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import java.io.File
import android.util.Base64
import org.json.JSONObject
import kotlinx.coroutines.CancellationException

class ReaderViewModel(application: Application) : AndroidViewModel(application) {
    val activityTracker by lazy { com.zhongbai233.epub.reader.util.ReadingActivityTracker(dataDir) }
    var showStatistics by mutableStateOf(false)
    var statisticsCurrentBook = false
    fun openStatistics(current: Boolean) { activityTracker.flush(); statisticsCurrentBook=current; showStatistics=true }
    suspend fun loadStatistics(current: Boolean): com.zhongbai233.epub.reader.ui.reader.ActivityReport = withContext(Dispatchers.IO) {
        val request=JSONObject().put("op","activity_report").put("today",java.text.SimpleDateFormat("yyyy-MM-dd",java.util.Locale.ROOT).format(java.util.Date()))
        if(current) currentBookId?.let {request.put("id",it)}
        val envelope=JSONObject(RustBridge.readingActivity(dataDir,request.toString()) ?: error(I18n.t("common.error_activity_load")))
        if(!envelope.optBoolean("ok")) error(envelope.optString("error"))
        jsonParser.decodeFromString<com.zhongbai233.epub.reader.ui.reader.ActivityReport>(envelope.getJSONObject("result").toString())
    }
    internal var pageVisible = false
        private set

    internal fun showReadingPage(visible: Boolean) {
        if (pageVisible == visible) return
        pageVisible = visible
        sampleActivity()
    }

    private fun sampleActivity() {
        activityTracker.sample(currentBookId, pageVisible, speech.player.audible)
    }

    private val context get() = getApplication<Application>()
    private val library = Library(context, loadImmediately = false)
    private var libraryStartup: Job? = null
    private var libraryRefresh: Job? = null
    private val currentBookUri get() = progress.uri
    val originalBookPath: String get() = currentBookUri.orEmpty()
    val currentBookId: String?
        get() = currentBookUri?.let { uri -> library.books.firstOrNull { it.uri == uri }?.id }
    private val prefs by lazy {
        context.getSharedPreferences("reader_settings", Context.MODE_PRIVATE)
    }
    private val importer = LibraryImporter(context, library)

    // ---- 书库状态 ----
    val books = mutableStateListOf<BookEntry>()
    var classification by mutableStateOf(com.zhongbai233.epub.reader.model.BookClassification()); private set
    var categoriesBusy by mutableStateOf(false); private set
    var categoriesError by mutableStateOf<String?>(null); private set
    var archivedBooks by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    private val shelfCovers by lazy {
        ShelfCoverLoader(viewModelScope, {uri->books.any {it.uri==uri}},
            {uri->libraryRenderObserver?.coverRequested(uri)},
            {uri->RustBridge.getShelfCover(dataDir, uri)?.let {Base64.decode(it, Base64.DEFAULT)}})
    }
    val coverCache get() = shelfCovers.cache
    internal var libraryRenderObserver: com.zhongbai233.epub.reader.ui.library.LibraryRenderObserver? = null
    internal var readerSelectionObserver: com.zhongbai233.epub.reader.ui.reader.ReaderSelectionObserver? = null

    // ---- 阅读状态 ----
    internal val progress = ReadingProgress(
        viewModelScope, prefs, library,
        onEntryChanged = { entry ->
            val index = books.indexOfFirst { it.uri == entry.uri }
            if (index >= 0) books[index] = entry
        },
        onNavigate = { closeReviewPanel(); selectChapter() },
        onError = { errorMessage = it },
    )
    private val opener = BookOpener(
        viewModelScope, library, dataDir,
        awaitStartup = { libraryStartup?.join() },
        reportError = { errorMessage = it },
        publish = ::showBook,
    )
    val currentBook get() = progress.book
    val currentChapter get() = progress.location.chapter
    val currentBlock get() = progress.location.block
    val currentCharOffset get() = progress.location.charOffset
    val currentPageLabel get() = progress.pageLabel
    val returnHistory get() = progress.history

    fun persistReadingSession() = progress.persist()
    fun goToPosition(chapter: Int, block: Int = 0, charOffset: Int = 0, remember: Boolean = true, scalarOffset: Boolean = false) {
        progress.jump(ReaderLocation(chapter, block, charOffset), remember = remember, scalarOffset = scalarOffset)
    }

    // ---- 阅读设置 ----
    var errorMessage by mutableStateOf<String?>(null)
        private set
    internal val settings = ReaderSettings(context, prefs, hasPreviousBook = progress.lastPath != null) {
        errorMessage = it
    }

    internal val speech = ReaderSpeech(context, prefs)
    internal val annotations = ReaderAnnotations(context, viewModelScope) { errorMessage = it }
    internal val corrections = ReaderCorrections(context, prefs, viewModelScope) {
        errorMessage = I18n.t("csc.download_failed")
    }
    internal val contribution = CorrectionContribution(viewModelScope, dataDir)

    private fun selectChapter() {
        speech.select(currentBook, currentChapter)
        corrections.select(currentBook, currentChapter)
    }

    // ---- 段评状态 ----
    var reviewChapterIndices by mutableStateOf<Set<Int>>(emptySet())
        private set
    var chapterReviews by mutableStateOf<Map<Int, Int>>(emptyMap())
        private set
    var showReviewPanel by mutableStateOf(false)
    var reviewPanelChapter by mutableStateOf<Int?>(null)
    var reviewPanelAnchor by mutableStateOf<String?>(null)
    var reviewPanelShowAll by mutableStateOf(false)

    // ---- 加载与备份状态 ----
    val isLoading get() = opener.busy
    val loadingMessage get() = opener.message
    var backupBusy by mutableStateOf(false)
        private set
    val backupAvailable: Boolean get() = !backupBusy && !isLoading && currentBook == null && !github.running && !nearby.connecting
    suspend fun <T> backupFileOperation(block: suspend ()->T): T {
        check(backupAvailable) { I18n.t("backup.wait") }
        backupBusy=true
        try { return withContext(kotlinx.coroutines.NonCancellable) {block()} }
        finally {backupBusy=false}
    }
    suspend fun backupOperation(action: String, path: String, expected: String?=null): JSONObject = backupFileOperation {
            libraryStartup?.join()
            val result=withContext(Library.disk) {
                val request=JSONObject().put("action",action).put("path",path)
                if(expected!=null) request.put("expected_manifest",expected)
                val envelope=JSONObject(RustBridge.backupTools(dataDir,request.toString()) ?: error("Missing backup result"))
                check(envelope.optBoolean("ok")) {envelope.optString("error")}
                if(action=="restore") library.reload()
                envelope.getJSONObject("result")
            }
            if(action=="restore") { loadLibrary(); progress.libraryRestored() }
            result
    }
    suspend fun backupProgress(): JSONObject? = withContext(Dispatchers.IO) {
        runCatching { JSONObject(RustBridge.backupTools(dataDir,"{\"action\":\"status\"}") ?: return@runCatching null).optJSONObject("result") }.getOrNull()
    }
    // ---- 局域网共享 ----
    var autoStartSharing by mutableStateOf(prefs.getBoolean("auto_start_sharing", false))
        private set
    val sharingLogs = mutableStateListOf<String>()

    // ---- 更新状态 ----
    var updateInfo by mutableStateOf<UpdateChecker.UpdateInfo?>(null)
        private set
    var showUpdateDialog by mutableStateOf(false)
        private set

    internal val textImport = TextImportSession(viewModelScope, booksDir) { openFromPath(it) }

    // ---- 搜索状态 ----
    var showSearch by mutableStateOf(false)
    internal val search = BookSearch(viewModelScope) { path, query ->
        withContext(Dispatchers.IO) {
            val json = RustBridge.searchBook(path, query) ?: return@withContext null
            try {
                jsonParser.decodeFromString<List<SearchResult>>(json)
            } catch (_: kotlinx.serialization.SerializationException) {
                null
            }
        }
    }
    val bookSharing by lazy {
        com.zhongbai233.epub.reader.ui.library.BookShareModel(
            dataDir, beforeImport = { github.cancelWork() },
        ) { refreshLibrary() }
    }
    var receivingSharedBooks by mutableStateOf(false)
    internal val github: GithubSync = GithubSync(
        context, prefs, viewModelScope,
        library = object : GithubSyncLibrary {
            override val busy get() = isLoading || backupBusy
            override val anchor get() = progress.anchor
            override suspend fun awaitStartup() { libraryStartup?.join(); progress.awaitSaved() }
            override val catalog = this@ReaderViewModel.library
            override fun refresh() = refreshAfterSync()
            override fun applyPosition(position: ReaderLocation) = progress.applyRemote(position)
            override suspend fun reloadAnnotations() = annotations.reload()
        },
        onAccountChanged = { bookSharing.cancelAuthenticatedWork() },
        onLoginError = contribution::loginFailed,
    )

    internal val nearby = NearbySync(
        context, viewModelScope, busy = { backupBusy || isLoading }, log = ::addLog,
        refreshLibrary = ::refreshLibrary,
    )

    private fun addLog(msg: String) {
        val ts = java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.getDefault()).format(java.util.Date())
        val entry = "[$ts] $msg"
        android.util.Log.d("SHARE-DBG", entry)
        viewModelScope.launch(Dispatchers.Main) {
            sharingLogs.add(entry)
            if (sharingLogs.size > 200) sharingLogs.removeAt(0)
        }
    }

    private val jsonParser = Json { 
        ignoreUnknownKeys = true 
        classDiscriminator = "type" 
    }

    init {
        viewModelScope.launch {
            while (isActive) {
                delay(1000)
                sampleActivity()
            }
        }
        settings.discoverFonts(viewModelScope)
        if (autoStartSharing) {
            nearby.startServer()
        }
        // Dispatch rather than running Main.immediate inside this constructor:
        // cached IO can otherwise return inline before later fields are ready.
        libraryStartup = viewModelScope.launch(Dispatchers.Main) {
            try {
                withContext(Library.disk) { refreshShelfFromDisk() }
                loadLibrary()
                val lastUri = progress.lastPath
                // A book explicitly opened during startup is waiting for this job.
                // Resuming the old book here would cancel that pending request.
                if (lastUri != null && opener.canResumeAtStartup) {
                    openFromPath(lastUri, progress.lastChapter)
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failure: Exception) {
                addLog("Library load failed: ${failure.message}")
                errorMessage = I18n.t("library.error_read_failed")
            }
        }
        nearby.discovery.start()
        // 启动时检查更新
        viewModelScope.launch {
            val info = UpdateChecker.checkForUpdate(BuildConfig.APP_VERSION_NAME)
            if (info != null) {
                updateInfo = info
                showUpdateDialog = true
            }
        }

    }

    // ---- 书库管理 ----

    private suspend fun refreshShelfFromDisk() {
        val summary = importer.reloadAndScan()
        if (summary.failures > 0) addLog("Library scan: ${summary.failures} file(s) unavailable")
    }

    private fun loadLibrary() {
        val snapshot = library.shelf
        androidx.compose.runtime.snapshots.Snapshot.withMutableSnapshot {
            classification = snapshot.classification
            archivedBooks = snapshot.archive
            snapshot.archiveError?.let { errorMessage = it }
            if (books != snapshot.books) {
                books.clear()
                books.addAll(snapshot.books)
            }
        }
    }

    /** Public refresh: scan books dir for new files + apply progress + reload library UI */
    fun refreshLibrary(): Job {
        libraryRefresh?.takeIf { it.isActive }?.let { return it }
        return viewModelScope.launch {
            try {
                libraryStartup?.join()
                val original = progress.anchor
                val target = withContext(Library.disk) {
                    refreshShelfFromDisk()
                    syncedPosition(original.path)
                }
                loadLibrary()
                if (original == progress.anchor && target != null) progress.applyRemote(target)
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failure: Exception) { errorMessage = failure.message ?: I18n.t("common.error_unknown") }
        }.also { libraryRefresh = it }
    }

    /** Rust validates and commits selected records before notifying the native viewport. */
    private fun syncedPosition(openPath: String?): ReaderLocation? {
        val arr = org.json.JSONArray(RustBridge.getSyncedProgress(dataDir) ?: return null)
        if (arr.length() == 0) return null
        library.reload()
        for (i in 0 until arr.length()) {
            val remote = arr.getJSONObject(i)
            if (remote.getString("path") == openPath) {
                return ReaderLocation(remote.getInt("chapter"), remote.getInt("block"), remote.getInt("char_offset"))
            }
        }
        return null
    }

    fun requestCover(uri: String) { shelfCovers.request(uri) }

    fun reportExportFailure(detail: String = "") { errorMessage = I18n.tf1("book.export_failed", detail) }

    fun renameBook(uri: String, title: String) = viewModelScope.launch {
        try {
            withContext(Library.disk) { library.rename(uri, title) }
            loadLibrary()
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (error: Exception) { errorMessage = error.message ?: I18n.t("common.error_unknown") }
    }

    fun categoriesAction(request: JSONObject, done: () -> Unit = {}) {
        if (categoriesBusy) return
        categoriesBusy = true; categoriesError = null
        viewModelScope.launch {
            try {
                withContext(Library.disk) {
                    val response = JSONObject(RustBridge.bookCategories(dataDir, request.toString()) ?: error("Missing category result"))
                    check(response.getBoolean("ok")) { response.optString("error") }
                    library.reload()
                }
                loadLibrary(); done()
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failure: Exception) {
                val message = failure.message.orEmpty()
                categoriesError = if (message.startsWith("category.error_")) I18n.t(message) else message
            } finally { categoriesBusy = false }
        }
    }

    fun archiveAction(hash: String, action: String) {
        github.cancelWork()
        viewModelScope.launch {
            try {
                val response=withContext(Library.disk) { JSONObject(RustBridge.bookArchive(dataDir,JSONObject().put("hash",hash).put("action",action).toString()) ?: error("Missing archive result")) }
                check(response.getBoolean("ok")) { response.optString("error") }
                withContext(Library.disk) { library.reload() }; loadLibrary()
                github.libraryChanged()
            } catch (error:Exception) { errorMessage=error.message }
        }
    }

    fun removeBook(entry: BookEntry) {
        removeBookByUri(entry.uri)
    }

    fun removeBookByUri(uri: String) {
        github.cancelWork()
        github.libraryChanged()
        viewModelScope.launch {
            try {
                if (withContext(Library.disk) { library.removeByUri(uri) }) {
                    coverCache.remove(uri)
                    progress.clearLastBookIfMatches(uri)
                    loadLibrary()
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (failure: Exception) { errorMessage = failure.message ?: I18n.t("common.error_unknown") }
        }
    }

    fun removeBookByIndex(index: Int) {
        if (index in books.indices) {
            removeBookByUri(books[index].uri)
        }
    }

    fun importBooksFromUris(uris: List<Uri>) {
        if (uris.isEmpty()) return
        val message = if (uris.size == 1) I18n.t("common.importing_book")
            else I18n.tf("common.importing_batch_books", uris.size.toString())
        opener.run(message, "common.error_import_failed_detail") {
            val summary = importer.importBatch(uris, progress = { index ->
                opener.showImportProgress(index, uris.size)
            }, text = textImport::open)
            if (summary.imported > 0) loadLibrary()
            val notice = summary.message()
            if (notice.isNotBlank()) Toast.makeText(context, notice, Toast.LENGTH_SHORT).show()
            if (summary.imported == 0) summary.firstFailure?.let {
                errorMessage = I18n.tf("common.error_import_failed_detail", it)
            }
        }
    }

    fun openFromUri(uri: Uri) = opener.run {
        importer.open(uri, textImport::open) { opener.open(it) }
    }

    fun performSearch() {
        currentBookUri?.let(search::submit)
    }

    private fun resetBookTools() {
        search.reset()
        showSearch = false
    }

    fun cancelPendingBookOpen() = opener.cancel()

    fun openFromPath(filePath: String, chapter: Int = 0) = opener.run {
        opener.open(File(filePath), chapter)
    }

    private fun showBook(result: OpenedBook) {
        resetBookTools()
        closeReviewPanel()
        reviewChapterIndices = result.reviewIndices
        chapterReviews = result.reviews
        progress.open(result)
        if (result.book.coverData != null) requestCover(result.entry.uri)
        loadLibrary()
        annotations.attach(result.entry, result.book)
        contribution.select(result.entry.id, result.entry.uri)
        selectChapter()
    }

    fun goToChapter(index: Int, remember: Boolean = true) {
        if (reviewChapterIndices.contains(index)) { openReviewPanel(index); return }
        goToPosition(index, remember = remember)
    }

    fun goBackChapter() = progress.back()
    fun nextChapter() = stepChapter(forward = true)
    fun prevChapter() = stepChapter(forward = false)

    private fun stepChapter(forward: Boolean) {
        val book = currentBook ?: return
        val next = adjacentChapter(currentChapter, forward, book.chapters.indices, reviewChapterIndices)
        if (next == null) {
            val message = if (forward) I18n.t("reader.at_last_chapter") else I18n.t("reader.at_first_chapter")
            Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
            return
        }
        progress.jump(ReaderLocation(next), remember = false)
        contribution.checkPrompt()
    }

    fun openReviewPanel(chapterIndex: Int, anchorId: String? = null) {
        showReviewPanel = true
        reviewPanelChapter = chapterIndex
        reviewPanelAnchor = anchorId
        reviewPanelShowAll = false
    }

    fun openReviewPanelForCurrentChapter() {
        val reviewCh = chapterReviews[currentChapter] ?: return
        showReviewPanel = true
        reviewPanelChapter = reviewCh
        reviewPanelAnchor = null
    }

    fun closeReviewPanel() {
        showReviewPanel = false
        reviewPanelChapter = null
        reviewPanelAnchor = null
        reviewPanelShowAll = false
    }

    fun commitFloatingPosition(book: EpubBook, target: ReaderLocation) = progress.commitFloating(book, target)

    fun updateAutoStartSharing(start: Boolean) {
        autoStartSharing = start
        prefs.edit().putBoolean("auto_start_sharing", start).apply()
    }

    fun closeBook() {
        opener.cancel()
        progress.close()
        annotations.detach()
        contribution.select(null, null)
        selectChapter()
        closeReviewPanel()
        reviewChapterIndices = emptySet()
        chapterReviews = emptyMap()
        resetBookTools()
    }

    fun dismissError() {
        errorMessage = null
    }

    fun dismissUpdateDialog() {
        showUpdateDialog = false
    }

    // ---- 存储路径 ----

    private val booksDir: String
        get() = File(context.filesDir, "books").also { it.mkdirs() }.absolutePath

    private val dataDir: String
        get() = context.filesDir.absolutePath

    fun exportFeedbackLogs(): String? {
        return try {
            val outDir = File(context.getExternalFilesDir(null) ?: context.filesDir, "feedback_logs")
            outDir.mkdirs()
            val outFile = File(outDir, "feedback_log_${System.currentTimeMillis()}.txt")

            val pkgInfo = context.packageManager.getPackageInfo(context.packageName, 0)
            val logsSnapshot = sharingLogs.toList()
            val booksSnapshot = books.toList()

            val report = buildString {
                appendLine("RustEpubReader Android Feedback Log")
                appendLine("generated_at=${java.util.Date()}")
                appendLine("package=${context.packageName}")
                appendLine("version_name=${pkgInfo.versionName ?: "unknown"}")
                appendLine("version_code=${androidx.core.content.pm.PackageInfoCompat.getLongVersionCode(pkgInfo)}")
                appendLine("device=${android.os.Build.MANUFACTURER} ${android.os.Build.MODEL}")
                appendLine("android=${android.os.Build.VERSION.RELEASE} (SDK ${android.os.Build.VERSION.SDK_INT})")
                appendLine("data_dir=$dataDir")
                appendLine("books_dir=$booksDir")
                appendLine("books_count=${booksSnapshot.size}")
                appendLine("sharing_server_running=${nearby.serverRunning}")
                appendLine("sharing_server_addr=${nearby.serverAddr}")
                appendLine("language=${settings.readerLanguage}")
                appendLine("----")
                appendLine("Books:")
                booksSnapshot.forEach {
                    appendLine("- ${it.title} | ${it.uri} | chapter=${it.lastChapter} | lastOpened=${it.lastOpened}")
                }
                appendLine("----")
                appendLine("Sharing Logs:")
                logsSnapshot.forEach { appendLine(it) }
            }

            outFile.writeText(report, Charsets.UTF_8)
            addLog("exportFeedbackLogs: ${outFile.absolutePath}")
            outFile.absolutePath
        } catch (e: Exception) {
            addLog("exportFeedbackLogs failed: ${e.message}")
            null
        }
    }

    private fun refreshAfterSync() {
        loadLibrary()
        if (currentBookUri != null && library.books.none { it.uri == currentBookUri }) closeBook()
    }

    override fun onCleared() {
        libraryRenderObserver = null
        cancelPendingBookOpen()
        bookSharing.close()
        activityTracker.close()
        github.close()
        super.onCleared()
        speech.destroy()
        corrections.close()
        nearby.close()
        textImport.close()
    }
}
