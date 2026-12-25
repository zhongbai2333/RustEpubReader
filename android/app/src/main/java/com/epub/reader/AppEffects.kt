package com.zhongbai233.epub.reader

import androidx.activity.ComponentActivity
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.zhongbai233.epub.reader.i18n.I18n
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel

@Composable
internal fun AppLifecycle(vm: ReaderViewModel) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, vm) {
        val tracker = vm.activityTracker
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> vm.github.setForeground(true)
                Lifecycle.Event.ON_RESUME -> {
                    I18n.refreshSystemLanguage()
                    tracker.foreground = true
                    tracker.touch()
                }
                Lifecycle.Event.ON_PAUSE -> {
                    tracker.foreground = false
                    tracker.pause()
                }
                Lifecycle.Event.ON_STOP -> {
                    vm.persistReadingSession()
                    vm.github.setForeground(false)
                    vm.bookSharing.cancel()
                }
                else -> Unit
            }
        }
        lifecycle.addObserver(observer)
        vm.github.setForeground(lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
        tracker.foreground = lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        onDispose {
            lifecycle.removeObserver(observer)
            vm.github.setForeground(false)
            tracker.foreground = false
            tracker.pause()
        }
    }
}

@Composable
internal fun SystemBarAppearance(activity: ComponentActivity, dark: Boolean, paper: Color, coversBars: Boolean, onShelf: Boolean) {
    LaunchedEffect(activity, dark, paper, coversBars, onShelf) {
        val controller = WindowCompat.getInsetsController(activity.window, activity.window.decorView)
        val light = if (coversBars) paper.luminance() >= 0.45f else !dark
        controller.isAppearanceLightStatusBars = light
        controller.isAppearanceLightNavigationBars = light
        if (onShelf) controller.show(WindowInsetsCompat.Type.systemBars())
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AppAlerts(vm: ReaderViewModel) {
    val uriHandler = LocalUriHandler.current
    // 错误提示
    vm.errorMessage?.let { msg ->
        AlertDialog(
            onDismissRequest = { vm.dismissError() },
            confirmButton = {
                TextButton(onClick = { vm.dismissError() }) { Text(I18n.t("error.ok")) }
            },
            title = { Text(I18n.t("error.title")) },
            text = { Text(I18n.message(msg)) },
        )
    }

    // 更新提示弹窗
    if (vm.showUpdateDialog) {
        vm.updateInfo?.let { info ->
            AlertDialog(
                onDismissRequest = { vm.dismissUpdateDialog() },
                confirmButton = {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        TextButton(
                            onClick = {
                                vm.dismissUpdateDialog()
                                runCatching { uriHandler.openUri(info.cdnDownloadUrl) }
                            }
                        ) {
                            Text(I18n.t("update.download_cdn"))
                        }
                        TextButton(
                            onClick = {
                                vm.dismissUpdateDialog()
                                runCatching { uriHandler.openUri(info.githubDownloadUrl) }
                            }
                        ) {
                            Text(I18n.t("update.download_github"))
                        }
                        TextButton(onClick = { vm.dismissUpdateDialog() }) {
                            Text(I18n.t("feedback.not_now"))
                        }
                    }
                },
                title = { Text(I18n.t("update.check")) },
                text = { Text(I18n.tf1("update.new_version", info.tagName)) },
            )
        }
    }
}

@Composable
internal fun BoxScope.ImportProgress(vm: ReaderViewModel, visible: Boolean) {
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(animationSpec = tween(0)),
        exit = fadeOut(animationSpec = tween(400)),
    ) {
        Box(
            Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator(modifier=Modifier.size(24.dp),strokeWidth=2.dp)
                vm.loadingMessage?.let { msg ->
                    Spacer(Modifier.height(16.dp))
                    Text(
                        text = I18n.message(msg),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
            }
        }
    }
}
