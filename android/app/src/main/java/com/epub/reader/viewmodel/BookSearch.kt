package com.zhongbai233.epub.reader.viewmodel

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.model.SearchResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** A native search may finish after cancellation. Only the current query can publish. */
internal class BookSearch(
    private val scope: CoroutineScope,
    private val search: suspend (String, String) -> List<SearchResult>?,
) {
    private var task: Job? = null
    var query by mutableStateOf("")
        private set
    var results by mutableStateOf<List<SearchResult>?>(null)
        private set
    var failed by mutableStateOf(false)
        private set

    fun reset(value: String = "") {
        task?.cancel()
        task = null
        query = value
        failed = false
        results = null
    }

    fun submit(path: String) {
        val term = query
        reset(term)
        if (term.isBlank()) return
        task = scope.launch {
            val found = search(path, term)
            if (isActive) {
                failed = found == null
                results = found
            }
        }
    }
}
