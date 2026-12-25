package com.zhongbai233.epub.reader.viewmodel

import com.zhongbai233.epub.reader.util.GitHubContributor.AuthResult
import com.zhongbai233.epub.reader.util.GitHubContributor.DeviceCode
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.*
import org.junit.Test
import kotlin.coroutines.Continuation
import kotlin.coroutines.resume
import kotlin.coroutines.suspendCoroutine

class GithubLoginTest {
    @Test fun lateCredentialCannotReplaceOrClearTheNextLogin() = runBlocking {
        val requests = mutableListOf<Continuation<AuthResult>>()
        val login = GithubLogin(this, request = {
            Result.success(DeviceCode("test", "code-${requests.size}", "", 60, 1))
        }, poll = { suspendCoroutine { requests.add(it) } })
        val users = mutableListOf<String>()
        fun start() = login.start(true, { users.add(it.username) }, { fail(it) })
        start()
        start()
        yield()
        assertEquals(1, requests.size)
        login.cancel()
        start()
        yield()
        requests.first().resume(AuthResult.Success("old", "first", true))
        yield()
        assertTrue(users.isEmpty())
        assertTrue(login.polling)
        assertEquals("code-1", login.userCode)
        requests.last().resume(AuthResult.Success("new", "second", true))
        yield()
        assertEquals(listOf("second"), users)
        assertFalse(login.polling)
        assertNull(login.userCode)
    }
}
