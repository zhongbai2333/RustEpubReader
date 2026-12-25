package com.zhongbai233.epub.reader

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.FileProvider
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

internal class ReaderExports(
    private val context: Context,
    private val scope: CoroutineScope,
    private val vm: ReaderViewModel,
) {
    var busy by mutableStateOf(false)
        private set
    var pending by mutableStateOf<List<String>?>(null)
        private set

    fun chooseBooks(paths: List<String>) { pending = paths.takeIf { it.isNotEmpty() } }
    fun cancelChoice() { pending = null }

    fun books(mode: String) {
        val paths = pending ?: return
        cancelChoice()
        share("application/epub+zip", I18n.t("book.export")) {
            withContext(Dispatchers.IO) {
                val dir = File(context.cacheDir, "exports/${UUID.randomUUID()}")
                val response = RustBridge.prepareBookExports(
                    context.filesDir.absolutePath, JSONArray(paths).toString(), dir.absolutePath, mode,
                )
                val result = JSONObject(checkNotNull(response))
                check(result.optBoolean("ok")) { result.optString("error") }
                val files = result.getJSONArray("paths")
                List(files.length()) { index ->
                    FileProvider.getUriForFile(context, "${context.packageName}.exports", File(files.getString(index)))
                }
            }
        }
    }

    fun annotations() = share("text/markdown", I18n.t("annotations.export_markdown")) {
        vm.annotations.export()?.let { listOf(it) }
    }

    private fun share(mime: String, title: String, prepare: suspend () -> List<Uri>?) {
        if (busy) return
        busy = true
        scope.launch {
            try {
                val uris = prepare() ?: return@launch
                check(uris.isNotEmpty()) { I18n.t("common.error_unknown") }
                val send = Intent(if (uris.size == 1) Intent.ACTION_SEND else Intent.ACTION_SEND_MULTIPLE).apply {
                    type = mime
                    if (uris.size == 1) putExtra(Intent.EXTRA_STREAM, uris.first())
                    else putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    clipData = ClipData.newUri(context.contentResolver, title, uris.first()).apply {
                        uris.drop(1).forEach { addItem(ClipData.Item(it)) }
                    }
                }
                context.startActivity(Intent.createChooser(send, title))
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                vm.reportExportFailure(failure.message ?: I18n.t("common.error_unknown"))
            } finally {
                busy = false
            }
        }
    }
}

@Composable
internal fun rememberReaderExports(vm: ReaderViewModel): ReaderExports {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    return remember(vm, context, scope) { ReaderExports(context, scope, vm) }
}

@Composable
internal fun BookExportDialog(exports: ReaderExports) {
    if (exports.pending != null) {
        AlertDialog(
            onDismissRequest = exports::cancelChoice,
            title = { Text(I18n.t("book.export")) },
            text = {
                Column {
                    listOf(
                        "original" to "export.mode_original", "corrections" to "export.mode_corrections",
                        "annotations" to "export.mode_annotations", "full" to "export.mode_full",
                    ).forEach { (mode, key) ->
                        TextButton(onClick = { exports.books(mode) }, modifier = Modifier.fillMaxWidth()) {
                            Text(I18n.t(key), modifier = Modifier.fillMaxWidth())
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = exports::cancelChoice) { Text(I18n.t("common.cancel")) } },
        )
    }
}
