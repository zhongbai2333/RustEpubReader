package com.zhongbai233.epub.reader.viewmodel

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.util.GitHubContributor
import kotlinx.coroutines.*

/** A draft belongs to one open book. Only the explicit submit action can publish it. */
internal class CorrectionContribution(private val scope: CoroutineScope, private val root: String) {
    private var entryId: String? = null
    private var path: String? = null
    private var preparation: Job? = null
    private var prompt: Job? = null
    private var submission: Job? = null
    private var prompted = false
    var visible by mutableStateOf(false)
        private set
    var status by mutableStateOf("")
        private set
    var inProgress by mutableStateOf(false)
        private set
    var prUrl by mutableStateOf<String?>(null)
        private set
    var samples by mutableStateOf("")
        private set
    val count get() = samples.lineSequence().count { it.isNotBlank() }

    fun select(id: String?, uri: String?) {
        preparation?.cancel()
        prompt?.cancel()
        submission?.cancel()
        submission = null
        entryId = id
        path = uri
        visible = false
        inProgress = false
        samples = ""
        status = ""
        prUrl = null
    }

    fun checkPrompt() {
        val bookId = entryId ?: return
        if (prompted || prompt?.isActive == true) return
        prompt = scope.launch {
            val count = try {
                withContext(Dispatchers.IO) { RustBridge.getCscCorrectionCount(root, bookId) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                return@launch // An optional prompt must not interrupt reading.
            }
            if (count >= 10 && !prompted) {
                prompted = true
                visible = true
            }
        }
    }

    fun prepare() {
        val bookId = entryId ?: return
        val uri = path ?: return
        if (inProgress) return
        visible = true
        samples = ""
        preparation?.cancel()
        preparation = scope.launch {
            try {
                samples = withContext(Dispatchers.IO) { RustBridge.collectCscSamples(root, uri, bookId).orEmpty() }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                status = failure.message ?: I18n.t("common.error_unknown")
            }
        }
    }

    fun edit(value: String) {
        if (inProgress) return
        preparation?.cancel()
        samples = value
    }

    fun loginFailed(message: String) { if (visible) status = message }

    fun submit(token: String?, username: String?) {
        val draft = samples
        if (inProgress || draft.isBlank() || token == null || username == null) return
        inProgress = true
        status = ""
        prUrl = null
        submission = scope.launch {
            try {
                when (val result = GitHubContributor.submitContribution(token, draft)) {
                    is GitHubContributor.ContributeResult.Success -> prUrl = result.prUrl
                    is GitHubContributor.ContributeResult.Error -> status = result.message
                }
            } finally {
                if (isActive) inProgress = false
            }
        }
    }

    fun dismiss() {
        preparation?.cancel()
        visible = false
        prompted = true
        status = ""
        prUrl = null
    }
}
