package com.zhongbai233.epub.reader.viewmodel

import com.zhongbai233.epub.reader.model.DiscoveredPeer
import com.zhongbai233.epub.reader.model.PairedDevice
import org.junit.Assert.*
import org.junit.Test

class PeerDiscoveryTest {
    private fun peer(id: String, addr: String = id) = DiscoveredPeer(id, "reader", addr)
    private fun paired(id: String) = PairedDevice(id, "reader", pairedAt = 0)

    @Test fun bothTransportsMergeByIdentityAndNeverIncludeThisDevice() {
        val directory = PeerDirectory()
        val dns = listOf(peer("me"), peer("a", "dns"), peer("b"), peer(""))
        assertEquals(listOf(peer("a"), peer("b")), directory.merge(listOf(peer("a")), dns, "me"))
        assertEquals(listOf(peer("a", "dns"), peer("b")), directory.merge(emptyList(), dns, "me"))
    }

    @Test fun cooldownIsPerPeerAndRotatesAcrossTrustedDevices() {
        val directory = PeerDirectory()
        val peers = listOf(peer("unknown"), peer("a"), peer("b"))
        val trusted = listOf(paired("a"), paired("b"))
        assertNull(directory.next(peers, emptyList(), 0))
        assertEquals("a", directory.next(peers, trusted, 0)?.deviceId)
        assertEquals("b", directory.next(peers, trusted, 1)?.deviceId)
        assertNull(directory.next(peers, trusted, 11_999))
        assertEquals("a", directory.next(peers, trusted, 12_000)?.deviceId)
        assertEquals("b", directory.next(peers, trusted, 30_000)?.deviceId)
    }

    @Test fun failedStartLeavesTheRunningListenerOwned() {
        val listener = ListenerOwner()
        val owner = Any()
        assertEquals("ready", listener.start(owner) { "ready" })
        assertThrows(IllegalStateException::class.java) {
            listener.start(Any()) { error("startup failed") }
        }
        var stopped = false
        listener.stop(owner) { stopped = true }
        assertTrue(stopped)
    }

    @Test fun lateShutdownCannotStopTheReplacementListener() {
        val listener = ListenerOwner()
        val first = Any()
        val second = Any()
        var stops = 0
        listener.start(first) {}
        listener.start(second) {}
        listener.stop(first) { fail("stopped the new listener") }
        repeat(2) { listener.stop(second) { stops++ } }
        assertEquals(1, stops)
    }
}
