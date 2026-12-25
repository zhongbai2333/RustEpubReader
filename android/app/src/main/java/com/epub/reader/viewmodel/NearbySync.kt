package com.zhongbai233.epub.reader.viewmodel

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.zhongbai233.epub.reader.RustBridge
import com.zhongbai233.epub.reader.i18n.I18n
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.io.File

internal class NearbySync(
    context: Context,
    private val scope: CoroutineScope,
    private val busy: () -> Boolean,
    private val log: (String) -> Unit,
    private val refreshLibrary: () -> Job,
) {
    private companion object { val server = ListenerOwner() }
    private val dataDir = context.filesDir.absolutePath
    private val booksDir get() = File(dataDir, "books").also { it.mkdirs() }.absolutePath
    private var serverJob: Job? = null
    var serverRunning by mutableStateOf(false)
        private set
    var serverAddr by mutableStateOf("")
        private set
    var pin by mutableStateOf("")
    var connectAddr by mutableStateOf("")
    var connectPin by mutableStateOf("")
    var status by mutableStateOf("")
        private set
    var connecting by mutableStateOf(false)
        private set

    val discovery: PeerDiscovery = PeerDiscovery(
        context, scope, canSync = { !connecting && !busy() },
        sync = { connect(it.addr, "", it.deviceId) }, log = log,
    )

    fun generatePin() {
        pin = RustBridge.generatePin().orEmpty()
    }

    fun startServer() {
        if (serverJob?.isCompleted == false) return
        if (pin.isEmpty()) generatePin()
        val code = pin
        if (code.length != 4) return
        val token = Any()
        serverJob = scope.launch {
            try {
                val address = withContext(Dispatchers.IO) {
                    server.start(token) {
                        ensureActive()
                        val response = JSONObject(checkNotNull(RustBridge.startSharingServer(dataDir, booksDir, code)))
                        check(response.optBoolean("ok")) { response.optString("error") }
                        response.getString("addr")
                    }
                }
                serverAddr = address
                serverRunning = true
                status = ""
                val identity = withContext(Dispatchers.IO) {
                    val request = JSONObject().put("op", "peer_identity").put("root", dataDir)
                    RustBridge.readingTools(request.toString())?.let { JSONObject(it).optJSONObject("result") }
                }
                if (identity != null) {
                    discovery.advertise(identity.optString("id"), identity.optString("name"), address.substringAfterLast(':').toIntOrNull() ?: 0)
                }
                awaitCancellation()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                status = failure.message ?: I18n.t("common.error_unknown")
            } finally {
                discovery.unpublish()
                withContext(NonCancellable + Dispatchers.IO) {
                    server.stop(token) { RustBridge.stopSharingServer() }
                }
                serverRunning = false
                serverAddr = ""
            }
        }
    }

    fun stopServer() { serverJob?.cancel() }

    fun manualSync() = connect(connectAddr.trim(), connectPin.trim(), "")

    fun connect(addr: String, code: String, deviceId: String) {
        if (addr.isBlank() || connecting || busy()) return
        connecting = true
        status = I18n.t("share.status_connecting")
        scope.launch {
            try {
                val response = withContext(Dispatchers.IO) {
                    val raw = RustBridge.connectAndListBooks(addr, code, deviceId, dataDir, booksDir)
                    JSONTokener(checkNotNull(raw) { "Missing peer response" }).nextValue()
                }
                when (response) {
                    is JSONArray -> {
                        refreshLibrary().join()
                        status = I18n.t("share.status_sync_done")
                        if (code.isNotEmpty()) discovery.reloadPaired()
                    }
                    is JSONObject -> {
                        val key = if (response.optString("phase") == "sync") "share.status_sync_failed" else "share.status_connect_failed"
                        status = I18n.tf1(key, response.optString("error", I18n.t("common.error_unknown")))
                    }
                    else -> error("Invalid peer response")
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                log("Peer connection failed: ${failure.javaClass.simpleName}")
                status = I18n.tf1("share.status_connect_failed", failure.message ?: I18n.t("common.error_unknown"))
            } finally {
                connecting = false
            }
        }
    }

    fun close() {
        stopServer()
        discovery.close()
    }
}
