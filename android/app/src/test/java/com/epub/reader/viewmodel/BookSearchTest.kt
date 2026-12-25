package com.zhongbai233.epub.reader.viewmodel

import com.zhongbai233.epub.reader.model.SearchResult
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.*
import org.junit.Test
import kotlin.coroutines.Continuation
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine

class BookSearchTest {
    @Test fun aLateNativeResultCannotReplaceAnotherBooksMatches() = runBlocking {
        lateinit var pending: Continuation<List<SearchResult>?>
        val hit = SearchResult(0, "title", 0, "text", 0, 4)
        val search = BookSearch(this) { path, _ ->
            if (path == "first") suspendCoroutine { pending = it } else listOf(hit)
        }
        search.reset("text")
        search.submit("first")
        yield()
        search.reset("text")
        search.submit("second")
        yield()
        pending.resume(emptyList())
        yield()
        assertEquals(listOf(hit), search.results)
        search.reset()
        assertNull(search.results)
        assertFalse(search.failed)
    }
}
