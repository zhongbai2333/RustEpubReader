package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.model.*
import com.zhongbai233.epub.reader.ui.theme.ReaderGeometry

// ─── 搜索对话框 ───

@Composable
fun SearchDialog(
    visible: Boolean,
    query: String,
    results: List<com.zhongbai233.epub.reader.model.SearchResult>?,
    failed: Boolean,
    onQueryChange: (String) -> Unit,
    onSearch: () -> Unit,
    onResultClick: (com.zhongbai233.epub.reader.model.SearchResult) -> Unit,
    onDismiss: () -> Unit,
) {
    if (!visible) return
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(I18n.t("search.title")) },
        text = {
            Column(modifier = Modifier.fillMaxWidth()) {
                OutlinedTextField(
                    value = query,
                    onValueChange = onQueryChange,
                    label = { Text(I18n.t("search.placeholder")) },
                    singleLine = true,
                    trailingIcon = {
                        IconButton(onClick = onSearch) {
                            Icon(Icons.Default.Search, contentDescription = null)
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                    shape = ReaderGeometry.Shape,
                )
                Spacer(modifier = Modifier.height(8.dp))
                if (failed || results?.isEmpty() == true) {
                    Text(
                        I18n.t(if (failed) "reader.error_epub_read_failed" else "search.no_results"),
                        fontSize = 13.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                LazyColumn(modifier = Modifier.heightIn(max = 350.dp)) {
                    val hits = results.orEmpty()
                    items(hits.size) { idx ->
                        val r = hits[idx]
                        Surface(
                            onClick = { onResultClick(r) },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Column(modifier = Modifier.padding(vertical = 6.dp)) {
                                Text(
                                    r.chapterTitle,
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 13.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    r.context,
                                    fontSize = 12.sp,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = onDismiss,
                shape = ReaderGeometry.Shape,
                contentPadding = ReaderGeometry.ButtonPadding,
            ) {
                Text(I18n.t("dialog.close"))
            }
        },
    )
}
