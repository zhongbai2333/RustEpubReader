package com.zhongbai233.epub.reader.viewmodel

/** All timestamps are monotonic. A server limit survives local edits and foreground changes. */
internal class GithubSyncSchedule {
    companion object {
        const val POLL_MS = 5_000L
        private const val DEFAULT_MS = 300_000L
    }

    private var lastAttempt: Long? = null
    private var interval = DEFAULT_MS
    private var uploadedRevision = 0L
    var throttled = false
        private set

    fun requestSoon() {
        if (!throttled) lastAttempt = null
    }

    fun onForeground() {
        if (interval == DEFAULT_MS) requestSoon()
    }

    fun canStart(now: Long): Boolean = !throttled || now - checkNotNull(lastAttempt) >= interval

    fun due(now: Long, revision: Long): Boolean {
        val elapsed = now - (lastAttempt ?: return true)
        return elapsed >= interval || (!throttled && revision != uploadedRevision && elapsed >= POLL_MS)
    }

    fun progressUploaded(revision: Long) {
        uploadedRevision = revision
    }

    fun finish(now: Long, retrySeconds: Long?, rateLimited: Boolean) {
        lastAttempt = now
        throttled = rateLimited
        interval = when {
            rateLimited -> (retrySeconds ?: 900L).coerceIn(300, 86_400) * 1000
            retrySeconds != null -> retrySeconds.coerceIn(1, 86_400) * 1000
            else -> DEFAULT_MS
        }
    }
}
