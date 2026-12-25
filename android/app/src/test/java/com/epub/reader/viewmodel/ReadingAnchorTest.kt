package com.zhongbai233.epub.reader.viewmodel

import org.junit.Assert.*
import org.junit.Test

class ReadingAnchorTest {
    @Test fun aNoticeCannotFollowTheReaderAcrossBooksReopensOrLocalJumps() {
        val original = ReadingAnchor("first.epub", revision = 2, navigation = 1)
        assertTrue(original.accepts(original, "first.epub"))
        assertFalse(original.accepts(original, "second.epub"))
        for (current in listOf(
            original.copy(path = null),
            original.copy(path = "second.epub"),
            original.copy(revision = 3),
            original.copy(navigation = 2),
        )) assertFalse(original.accepts(current, "first.epub"))
    }
}
