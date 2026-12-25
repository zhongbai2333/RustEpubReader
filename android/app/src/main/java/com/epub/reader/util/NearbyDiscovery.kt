package com.zhongbai233.epub.reader.util

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import com.zhongbai233.epub.reader.model.DiscoveredPeer
import java.util.ArrayDeque
import java.util.UUID

/** DNS-SD supplies addresses only. Peer authentication belongs to the native sharing protocol. */
class NearbyDiscovery(context: Context, private val changed: (List<DiscoveredPeer>) -> Unit) {
    private companion object { const val TYPE = "_epubreader._tcp." }
    private val manager = context.getSystemService(Context.NSD_SERVICE) as NsdManager
    private val main = Handler(Looper.getMainLooper())
    private var browser: NsdManager.DiscoveryListener? = null
    private var registration: NsdManager.RegistrationListener? = null
    private val peers = mutableMapOf<String, DiscoveredPeer>()
    private var ownId = ""
    private var epoch = 0
    private val present = mutableMapOf<String, NsdServiceInfo>()
    private val queue = ArrayDeque<NsdServiceInfo>()
    private var resolving = false

    fun start() {
        if (browser != null) return
        val generation = ++epoch
        val listener = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(type: String) {}
            override fun onDiscoveryStopped(type: String) = stopped()
            override fun onStartDiscoveryFailed(type: String, code: Int) = stopped()
            override fun onStopDiscoveryFailed(type: String, code: Int) {}

            private fun stopped() {
                main.post {
                    if (generation != epoch) return@post
                    clearBrowser()
                    changed(emptyList())
                }
            }

            override fun onServiceLost(info: NsdServiceInfo) {
                main.post {
                    if (generation != epoch) return@post
                    present.remove(info.serviceName)
                    if (peers.remove(info.serviceName) != null) changed(peers.values.toList())
                }
            }

            override fun onServiceFound(info: NsdServiceInfo) {
                if (!info.serviceType.startsWith(TYPE.removeSuffix("."))) return
                main.post {
                    if (generation != epoch || info.serviceName in present) return@post
                    present[info.serviceName] = info
                    queue.add(info)
                    resolveNext(generation)
                }
            }
        }
        browser = listener
        runCatching { manager.discoverServices(TYPE, NsdManager.PROTOCOL_DNS_SD, listener) }
            .onFailure { clearBrowser() }
    }

    // Older Android versions allow a single outstanding resolution per listener.
    @Suppress("DEPRECATION")
    private fun resolveNext(generation: Int) {
        if (epoch != generation || resolving) return
        var next = queue.poll() ?: return
        while (present[next.serviceName] !== next) next = queue.poll() ?: return
        val request = next
        resolving = true
        val listener = object : NsdManager.ResolveListener {
            private fun complete(service: NsdServiceInfo?) {
                main.post {
                    if (generation != epoch) return@post
                    resolving = false
                    // A service can disappear and return under the same name while resolving.
                    if (present[request.serviceName] === request) {
                        val peer = service?.let(::peerFrom)
                        if (peer == null) present.remove(request.serviceName)
                        else {
                            peers[request.serviceName] = peer
                            changed(peers.values.toList())
                        }
                    }
                    resolveNext(generation)
                }
            }
            override fun onResolveFailed(service: NsdServiceInfo, code: Int) = complete(null)
            override fun onServiceResolved(service: NsdServiceInfo) = complete(service)
        }
        runCatching { manager.resolveService(request, listener) }
            .onFailure { listener.onResolveFailed(request, NsdManager.FAILURE_INTERNAL_ERROR) }
    }

    @Suppress("DEPRECATION")
    private fun peerFrom(service: NsdServiceInfo): DiscoveredPeer? {
        val id = service.attributes["id"]?.toString(Charsets.UTF_8) ?: return null
        val host = service.host?.hostAddress ?: return null
        if (id == ownId || runCatching { UUID.fromString(id) }.isFailure) return null
        if (host.isBlank() || ':' in host || service.port !in 1..65535) return null
        val name = service.attributes["name"]?.toString(Charsets.UTF_8)?.take(80) ?: service.serviceName
        return DiscoveredPeer(id, name, "$host:${service.port}", System.currentTimeMillis() / 1000)
    }

    fun publish(id: String, name: String, port: Int) {
        ownId = id
        peers.entries.removeAll { it.value.deviceId == id }
        changed(peers.values.toList())
        unpublish()
        if (port !in 1..65535 || id.isEmpty()) return
        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {}
            override fun onRegistrationFailed(info: NsdServiceInfo, code: Int) {
                main.post { if (registration === this) registration = null }
            }
            override fun onServiceUnregistered(info: NsdServiceInfo) {}
            override fun onUnregistrationFailed(info: NsdServiceInfo, code: Int) {}
        }
        registration = listener
        runCatching {
            val info = NsdServiceInfo().apply {
                serviceName = "reader-${id.take(24)}"
                serviceType = TYPE
                this.port = port
                setAttribute("id", id)
                setAttribute("name", name.take(80))
            }
            manager.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
        }.onFailure { registration = null }
    }

    fun unpublish() {
        registration?.let { runCatching { manager.unregisterService(it) } }
        registration = null
    }

    private fun clearBrowser() {
        epoch++
        browser = null
        peers.clear()
        present.clear()
        queue.clear()
        resolving = false
    }

    fun close() {
        val previous = browser
        clearBrowser()
        previous?.let { runCatching { manager.stopServiceDiscovery(it) } }
        unpublish()
    }
}
