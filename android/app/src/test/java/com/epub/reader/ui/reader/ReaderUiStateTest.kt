package com.zhongbai233.epub.reader.ui.reader

import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.SaverScope
import com.zhongbai233.epub.reader.ui.library.LibraryNavigation
import org.junit.Assert.*
import org.junit.Test

class ReaderUiStateTest {
    private fun <T> restore(saver: Saver<T, Any>, state: T): T {
        val scope = SaverScope { it is String || it is Boolean }
        val saved = with(saver) { checkNotNull(scope.save(state)) }
        return checkNotNull(saver.restore(saved))
    }

    @Test fun restoresTheRightSheetWithoutAnUnfinishedGesture() {
        for (sheet in ReaderPreferencePanel.entries) {
            val controls = ReaderControls().apply {
                panel = sheet
                menuOpen = true
                touching = true
                interaction = 42
            }
            val result = restore(ReaderControls.saver, controls)
            assertEquals(sheet, result.panel)
            assertEquals(sheet != ReaderPreferencePanel.Speech, result.settingsVisible)
            assertFalse(result.menuOpen)
            assertFalse(result.touching)
            assertEquals(0L, result.interaction)
        }
    }

    @Test fun preservesTheShelfQueryWhileVisitingSync() {
        val library = LibraryNavigation(true).apply {
            query = "中文 😀"
            searching = true
        }
        val result = restore(LibraryNavigation.saver, library)
        assertTrue(result.syncTab)
        assertTrue(result.searching)
        assertEquals(library.query, result.query)
        assertFalse(result.settingsVisible)
    }

    @Test fun settingsBlockTapsUntilDismissed() {
        val controls = ReaderControls()
        controls.panel = ReaderPreferencePanel.Display
        controls.toggle()
        assertFalse(controls.visible)
        controls.panel = null
        controls.toggle()
        assertTrue(controls.visible)
        controls.introducing = true
        assertTrue(restore(ReaderControls.saver, controls).introducing)
    }
}
