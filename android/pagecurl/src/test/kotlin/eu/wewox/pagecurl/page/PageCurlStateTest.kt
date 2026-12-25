package eu.wewox.pagecurl.page

import androidx.compose.ui.unit.Constraints
import eu.wewox.pagecurl.ExperimentalPageCurlApi
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

@OptIn(ExperimentalPageCurlApi::class)
class PageCurlStateTest {
    @Test fun restoreBeforeFirstLayoutKeepsTargetUntilPageCountIsKnown() = runBlocking {
        for (spread in listOf(false, true)) {
            val state = PageCurlState()
            state.snapTo(3)
            assertEquals(3, state.current)
            state.setup(6, Constraints.fixed(800, 1000), spread)
            assertEquals(3, state.current)
        }
    }

    @Test fun restoredPageIsClampedWhenMeasured() = runBlocking {
        val state = PageCurlState()
        state.snapTo(-1)
        assertEquals(0, state.current)
        state.snapTo(8)
        state.setup(4, Constraints.fixed(800, 1000))
        assertEquals(3, state.current)
        state.snapTo(6)
        assertEquals(3, state.current)
    }
}
