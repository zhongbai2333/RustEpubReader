package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.content.SharedPreferences
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.model.Library
import com.zhongbai233.epub.reader.model.ReaderLocation
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.util.GitHubContributor
import com.zhongbai233.epub.reader.util.GitHubTokenStore
import com.zhongbai233.epub.reader.util.canApplyGithubSync
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** The reader owns book navigation and library mutations. All callbacks run on Main. */
internal interface GithubSyncLibrary {
    val busy: Boolean
    val anchor: ReadingAnchor
    suspend fun awaitStartup()
    val catalog: Library
    fun refresh()
    fun applyPosition(position: ReaderLocation): Boolean
    suspend fun reloadAnnotations()
}

internal class GithubSync(
    private val context: Context,
    private val prefs: SharedPreferences,
    private val scope: CoroutineScope,
    private val library: GithubSyncLibrary,
    private val onAccountChanged: () -> Unit,
    private val onLoginError: (String) -> Unit,
) {
    private val dataDir = context.filesDir.absolutePath
    val login = GithubLogin(scope)
    var token by mutableStateOf(GitHubTokenStore.load(context))
        private set
    var username by mutableStateOf(if (token != null) prefs.getString("github_username", null) else null)
        private set
    var repoAuthorized by mutableStateOf(token != null && prefs.getBoolean("github_repo_authorized", false))
        private set
    var enabled by mutableStateOf(prefs.getBoolean("github_sync_enabled", false))
        private set
    var contributions by mutableStateOf(prefs.getBoolean("github_sync_contributions", false))
        private set
    var needsAuth by mutableStateOf(enabled && (username == null || !repoAuthorized))
        private set
    var running by mutableStateOf(false)
        private set
    var lastSuccess by mutableStateOf<Long?>(null)
        private set
    var status by mutableStateOf("")
        private set
    var failures by mutableStateOf<List<String>>(emptyList())
        private set
    var meter by mutableStateOf<JSONObject?>(null)
        private set
    var throttled by mutableStateOf(false)
        private set

    val canSync get() = enabled && !needsAuth && !running && !throttled && !library.busy

    private var schedule = GithubSyncSchedule()
    private var foreground = false
    private var generation = 0L
    private var ticker: Job? = null
    private var syncJob: Job? = null

    fun startLogin(privateSync: Boolean = false, enableAfterLogin: Boolean = privateSync) {
        if (login.polling) return
        status = ""
        login.start(privateSync, success = { auth ->
            // Replace the session only after the credential has been stored successfully.
            GitHubTokenStore.save(context, auth.token).getOrThrow()
            replaceAccount(auth)
            if (enableAfterLogin && auth.repoAuthorized) {
                updateEnabled(true)
                syncNow()
            } else if (privateSync && !auth.repoAuthorized) {
                needsAuth = true
                status = I18n.t("account.scope_missing")
            }
        }, failure = { message ->
            status = message
            onLoginError(message)
        })
    }

    fun logout() {
        login.cancel()
        GitHubTokenStore.delete(context)
        replaceAccount(null)
    }

    private fun replaceAccount(auth: GitHubContributor.AuthResult.Success?) {
        cancelWork()
        onAccountChanged()
        token = auth?.token
        username = auth?.username
        repoAuthorized = auth?.repoAuthorized == true
        enabled = false
        needsAuth = false
        prefs.edit().putString("github_username", username)
            .putBoolean("github_repo_authorized", repoAuthorized)
            .putBoolean("github_sync_enabled", false).apply()
        schedule = GithubSyncSchedule()
        lastSuccess = null
        status = ""
        failures = emptyList()
        throttled = false
        updateTicker()
    }

    fun updateContributions(value: Boolean) {
        if (running) return
        contributions = value
        prefs.edit().putBoolean("github_sync_contributions", value).apply()
    }

    fun updateEnabled(value: Boolean) {
        enabled = value
        prefs.edit().putBoolean("github_sync_enabled", value).apply()
        if (value) {
            needsAuth = username == null || !repoAuthorized
            schedule.requestSoon()
        } else {
            cancelWork()
            login.cancel()
        }
        updateTicker()
    }

    fun prepareSync() {
        if (!repoAuthorized || needsAuth || username == null) {
            startLogin(privateSync = true)
        } else {
            updateEnabled(true)
            syncNow()
        }
    }

    fun setForeground(value: Boolean) {
        if (foreground == value) return
        foreground = value
        if (value) schedule.onForeground() else cancelWork()
        updateTicker()
    }

    private fun updateTicker() {
        if (!enabled || !foreground || needsAuth) {
            ticker?.cancel()
            ticker = null
        } else if (ticker?.isActive != true) {
            ticker = scope.launch {
                while (isActive) {
                    delay(GithubSyncSchedule.POLL_MS)
                    val now = SystemClock.elapsedRealtime()
                    if (throttled && schedule.canStart(now)) throttled = false
                    if (canSync && schedule.due(now, library.anchor.revision)) {
                        syncNow()
                    }
                }
            }
        }
    }

    fun cancelWork() {
        generation++
        if (running) {
            RustBridge.cancelGithubSync()
            status = ""
        }
        syncJob?.cancel()
        syncJob = null
        meter = null
        running = false
    }

    fun libraryChanged() = schedule.requestSoon()

    fun close() {
        ticker?.cancel()
        cancelWork()
        login.cancel()
    }

    fun syncNow() = runStages(retryFailed = false)

    fun retryFiles() = runStages(retryFailed = true)

    private fun runStages(retryFailed: Boolean) {
        if (!enabled || !foreground || running || needsAuth || library.busy) return
        if (!schedule.canStart(SystemClock.elapsedRealtime())) return
        val credential = token ?: return
        val owner = username ?: return
        val session = generation
        val anchor = library.anchor
        val nativeEpoch = RustBridge.githubSyncEpoch()
        val countContributions = contributions
        fun current() = canApplyGithubSync(session, generation, owner, username, enabled, foreground)

        throttled = false
        running = true
        status = I18n.t("cloud.syncing")
        syncJob = scope.launch {
            val progress = launch {
                while (isActive && current()) {
                    val reading = withContext(Dispatchers.IO) {
                        runCatching { RustBridge.githubSyncStatus(dataDir)?.let { JSONObject(it) } }.getOrNull()
                    }
                    if (current()) meter = reading
                    delay(200)
                }
            }
            var retrySeconds: Long? = null
            var rateLimited = false
            try {
                library.awaitStartup()
                for (progressOnly in listOf(true, false)) {
                    if (!current()) return@launch
                    status = I18n.t(if (progressOnly) "cloud.progress_syncing" else "cloud.books_syncing")
                    val prepared = withContext(Dispatchers.IO) {
                        val response = RustBridge.runGithubSync(
                            dataDir, credential, owner, nativeEpoch, countContributions, progressOnly, retryFailed,
                        )
                        decode(response).toString()
                    }
                    while (library.busy) delay(100)
                    if (!current()) return@launch
                    val openPath = library.anchor.path.orEmpty()
                    val catalog = library.catalog
                    val result = withContext(Library.disk) {
                        val applied = decode(RustBridge.applyGithubSync(dataDir, prepared, openPath, nativeEpoch))
                        // Publish the corresponding disk snapshot before a queued book open can read it.
                        catalog.reload()
                        applied
                    }
                    // Both the account and the visible book can change during disk IO.
                    if (!current()) return@launch
                    library.refresh()
                    if (progressOnly) schedule.progressUploaded(anchor.revision)
                    // Rust verifies the EPUB hash during admission. Never hash the
                    // entire file a second time or retain a rejected offer for later.
                    result.optJSONObject("offer")?.let { position ->
                        if (anchor.accepts(library.anchor, position.getString("path"))) {
                            library.applyPosition(ReaderLocation(position.getInt("chapter"),
                                position.getInt("block"), position.getInt("char_offset")))
                        }
                    }
                    showResult(result, progressOnly)
                    library.reloadAnnotations()
                    if (!current()) return@launch
                    for (key in listOf("terminal_error", "annotation_error")) {
                        if (!result.isNull(key)) error(result.getString(key))
                    }
                    retrySeconds = if (result.isNull("next_retry_after")) null else result.getLong("next_retry_after")
                    lastSuccess = System.currentTimeMillis()
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                if (!current()) return@launch
                val message = error.message ?: I18n.t("cloud.failed")
                rateLimited = message.startsWith("RETRY_AFTER:")
                retrySeconds = if (rateLimited) message.substringAfter(":").substringBefore(":").toLongOrNull() else null
                showError(message, rateLimited)
            } finally {
                progress.cancel()
                if (session == generation) {
                    meter = null
                    running = false
                    schedule.finish(SystemClock.elapsedRealtime(), retrySeconds, rateLimited)
                    throttled = schedule.throttled
                    updateTicker()
                }
            }
        }
    }

    private fun decode(raw: String?): JSONObject {
        val response = JSONObject(checkNotNull(raw) { "Missing native sync result" })
        check(response.getBoolean("ok")) { response.getString("error") }
        return response.getJSONObject("result")
    }

    private fun showResult(result: JSONObject, progressOnly: Boolean) {
        status = "${I18n.t("cloud.done")} (↑ ${result.getInt("uploaded")}, ↓ ${result.getInt("downloaded")}, ${I18n.t("cloud.skipped")}: ${result.getInt("skipped")})"
        if (!progressOnly) {
            val failed = result.optJSONArray("failed")
            failures = if (failed == null) emptyList() else List(failed.length()) { failed.getJSONObject(it).optString("title") }
            if (failures.isNotEmpty()) status += " · ${I18n.tf1("cloud.files_failed", failures.size.toString())}"
        }
    }

    private fun showError(message: String, rateLimited: Boolean) {
        needsAuth = message.startsWith("REAUTHORIZE:") || message.contains("login expired")
        if (needsAuth) {
            repoAuthorized = false
            prefs.edit().putBoolean("github_repo_authorized", false).apply()
            status = I18n.t("cloud.need_auth")
        } else {
            val detail = if (rateLimited) message.substringAfter(":").substringAfter(":") else message
            status = "${I18n.t("cloud.failed")}: $detail"
        }
    }
}
