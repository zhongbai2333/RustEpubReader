package com.zhongbai233.epub.reader

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.lifecycle.viewmodel.compose.viewModel
import com.zhongbai233.epub.reader.ui.theme.EpubReaderTheme
import com.zhongbai233.epub.reader.viewmodel.ReaderViewModel

class MainActivity : ComponentActivity() {
    private var pendingShareLink by mutableStateOf<String?>(null)

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        pendingShareLink = intent.data?.takeIf { it.scheme == "rustepubreader" }?.toString()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        pendingShareLink = intent?.data?.takeIf { it.scheme == "rustepubreader" }?.toString()
        enableEdgeToEdge()

        setContent {
            val vm: ReaderViewModel = viewModel()
            LaunchedEffect(vm) {
                if (BuildConfig.DEBUG && packageName == "local.reader.floating" && intent.getBooleanExtra("floating_preview", false)) {
                    vm.settings.updateLanguage("zh_cn")
                    vm.settings.markReaderIntroductionShown()
                    val sample = if (intent.getBooleanExtra("floating_fixture", false)) {
                        java.io.File(cacheDir, "floating-test.epub")
                    } else {
                        java.io.File(filesDir, "floating.epub")
                    }
                    vm.openFromPath(sample.path, intent.getIntExtra("preview_chapter", 0))
                }
                // Isolated debug preview uses synthetic text; never opens a user's book.
                if (BuildConfig.DEBUG && packageName.startsWith("local.reader.") && intent.getBooleanExtra("txt_import_preview", false)) {
                    vm.settings.updateLanguage("zh_cn")
                    vm.settings.markReaderIntroductionShown()
                    val sample = java.io.File(cacheDir, "TXT preview.txt")
                    assets.open("txt-preview.txt").use { input -> sample.outputStream().use { input.copyTo(it) } }
                    vm.textImport.open(sample)
                }
                if (BuildConfig.READER_PERFORMANCE_CHECKS && intent.getBooleanExtra("shelf_performance", false)) {
                    Class.forName("com.zhongbai233.epub.reader.ui.reader.ShelfPerformanceHooks")
                        .getMethod("attach", MainActivity::class.java, ReaderViewModel::class.java).invoke(null, this@MainActivity, vm)
                }
            }
            val systemDark = androidx.compose.foundation.isSystemInDarkTheme()
            val ambient = com.zhongbai233.epub.reader.ui.reader.automaticReadingAppearance(vm.settings.appearanceLinkage.usesAmbient)
            SideEffect { vm.settings.updateAppearanceSignals(systemDark,ambient.dark,ambient.available) }

            EpubReaderTheme(darkTheme = vm.settings.appearanceLinkage.appDark(systemDark,ambient.dark)) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = MaterialTheme.colorScheme.background,
                ) {
                    ReaderApp(vm, pendingShareLink) { pendingShareLink = null }
                }
            }
        }
    }
}
