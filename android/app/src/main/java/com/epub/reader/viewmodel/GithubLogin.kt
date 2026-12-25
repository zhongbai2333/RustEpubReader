package com.zhongbai233.epub.reader.viewmodel

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.util.GitHubContributor
import com.zhongbai233.epub.reader.util.GitHubContributor.AuthResult
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch

/** Device-code polling is independent of synchronization and may outlive a trip to the browser. */
internal class GithubLogin(
    private val scope: CoroutineScope,
    private val request: suspend (Boolean) -> Result<GitHubContributor.DeviceCode> = GitHubContributor::requestDeviceCode,
    private val poll: suspend (GitHubContributor.DeviceCode) -> AuthResult = GitHubContributor::pollForToken,
) {
    private var job: Job? = null
    private var generation = 0L
    var polling by mutableStateOf(false)
        private set
    var forSync by mutableStateOf(false)
        private set
    var userCode by mutableStateOf<String?>(null)
        private set

    fun start(privateSync: Boolean, success: (AuthResult.Success) -> Unit, failure: (String) -> Unit) {
        if (polling) return
        val attempt = ++generation
        polling = true
        forSync = privateSync
        job = scope.launch {
            try {
                val device = request(privateSync).getOrThrow()
                ensureActive()
                userCode = device.userCode
                val result = poll(device)
                ensureActive()
                when (result) {
                    is AuthResult.Success -> success(result)
                    is AuthResult.Error -> failure(result.message)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                ensureActive()
                failure(error.message ?: I18n.t("sync.error_github_login_failed"))
            } finally {
                if (attempt == generation) clear()
            }
        }
    }

    fun cancel() {
        generation++
        job?.cancel()
        clear()
    }

    private fun clear() {
        job = null
        polling = false
        forSync = false
        userCode = null
    }
}
