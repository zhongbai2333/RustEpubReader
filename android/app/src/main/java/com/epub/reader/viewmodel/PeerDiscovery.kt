package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import android.net.wifi.WifiManager
import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.model.DiscoveredPeer
import com.zhongbai233.epub.reader.model.PairedDevice
import com.zhongbai233.epub.reader.util.NearbyDiscovery
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.Json

/** Merge transport sightings by stable device identity, never by display name. */
internal class PeerDirectory {
    private val attempts = mutableMapOf<String, Long>()

    fun merge(udp: List<DiscoveredPeer>, dns: List<DiscoveredPeer>, ownId: String) =
        (udp + dns).filter { it.deviceId.isNotBlank() && it.deviceId != ownId }.distinctBy { it.deviceId }

    fun next(peers: List<DiscoveredPeer>, paired: List<PairedDevice>, now: Long): DiscoveredPeer? {
        val trusted = paired.mapTo(mutableSetOf()) { it.deviceId }
        attempts.keys.retainAll(trusted)
        val peer = peers.filter { it.deviceId in trusted }
            .minByOrNull { attempts[it.deviceId] ?: Long.MIN_VALUE } ?: return null
        val last = attempts[peer.deviceId]
        if (last != null && now - last < 12_000L) return null
        attempts[peer.deviceId] = now
        return peer
    }
}

/** A late close from a destroyed Activity must not stop a newer native listener. */
internal class ListenerOwner {
    private var owner: Any? = null
    @Synchronized fun <T> start(token: Any, start: () -> T): T {
        val result = start()
        owner = token
        return result
    }

    @Synchronized fun stop(token: Any, stop: () -> Unit) {
        if (owner !== token) return
        owner = null
        stop()
    }
}

internal class PeerDiscovery(
    private val context: Context,
    private val scope: CoroutineScope,
    private val canSync: () -> Boolean,
    private val sync: (DiscoveredPeer) -> Unit,
    private val log: (String) -> Unit,
) {
    private companion object {
        val listener = ListenerOwner()
        val json = Json { ignoreUnknownKeys = true }
    }
    private val dataDir = context.filesDir.absolutePath
    private val directory = PeerDirectory()
    private val refreshRequests = Channel<Unit>(Channel.CONFLATED)
    private var polling: Job? = null
    private var pairingLoad: Job? = null
    private var ownId = ""
    private var udp = emptyList<DiscoveredPeer>()
    private var dns = emptyList<DiscoveredPeer>()
    private val bonjour = runCatching {
        NearbyDiscovery(context) { peers ->
            dns = peers
            publishPeers()
        }
    }.getOrNull()
    var peers by mutableStateOf<List<DiscoveredPeer>>(emptyList())
        private set
    var paired by mutableStateOf<List<PairedDevice>>(emptyList())
        private set

    private fun publishPeers() {
        if (polling?.isActive != true) return
        peers = directory.merge(udp, dns, ownId)
        if (canSync()) directory.next(peers, paired, SystemClock.elapsedRealtime())?.let(sync)
    }

    fun reloadPaired() {
        pairingLoad?.cancel()
        pairingLoad = scope.launch {
            try {
                paired = withContext(Dispatchers.IO) {
                    val raw = RustBridge.getPairedDevices(dataDir) ?: return@withContext emptyList()
                    json.decodeFromString<List<PairedDevice>>(raw)
                }
                publishPeers()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                log("Cannot read paired devices: ${failure.javaClass.simpleName}")
            }
        }
    }

    fun remove(deviceId: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { RustBridge.removePairedDevice(dataDir, deviceId) }
                reloadPaired()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                log("Cannot remove paired device: ${failure.javaClass.simpleName}")
            }
        }
    }

    fun advertise(id: String, name: String, port: Int) {
        ownId = id
        bonjour?.publish(id, name, port)
        publishPeers()
    }

    fun unpublish() { bonjour?.unpublish() }

    fun start() {
        bonjour?.start()
        if (polling?.isActive == true) return
        reloadPaired()
        val token = Any()
        polling = scope.launch {
            val multicast = acquireMulticastLock()
            try {
                val listening = startListener(token)
                while (isActive) {
                    if (listening) udp = readPeers()
                    publishPeers()
                    withTimeoutOrNull(3000) { refreshRequests.receive() }
                }
            } finally {
                runCatching { multicast?.release() }
                withContext(NonCancellable + Dispatchers.IO) {
                    listener.stop(token) { RustBridge.stopDiscoveryListener() }
                }
            }
        }
    }

    private fun acquireMulticastLock() = runCatching {
        val wifi = context.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
        wifi?.createMulticastLock("epub_reader_discovery")?.apply {
            setReferenceCounted(false)
            acquire()
        }
    }.getOrNull()

    private suspend fun startListener(token: Any): Boolean = try {
        withContext(Dispatchers.IO) {
            listener.start(token) {
                ensureActive()
                RustBridge.startDiscoveryListener(dataDir)
            }
        }
        true
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (failure: Exception) {
        // DNS-SD and automatic sync still work without UDP.
        log("Cannot start UDP discovery: ${failure.javaClass.simpleName}")
        false
    }

    private suspend fun readPeers(): List<DiscoveredPeer> = try {
        withContext(Dispatchers.IO) {
            json.decodeFromString<List<DiscoveredPeer>>(RustBridge.getDiscoveredPeers() ?: "[]")
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (failure: Exception) {
        log("Discovery refresh failed: ${failure.javaClass.simpleName}")
        emptyList()
    }

    fun refresh() { refreshRequests.trySend(Unit) }

    fun close() {
        polling?.cancel()
        pairingLoad?.cancel()
        bonjour?.close()
        udp = emptyList()
        dns = emptyList()
        peers = emptyList()
    }
}
