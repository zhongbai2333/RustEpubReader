package com.zhongbai233.epub.reader.viewmodel

import org.junit.Assert.*
import org.junit.Test

class GithubSyncScheduleTest {
    private val schedule = GithubSyncSchedule()

    @Test fun minimumServerDelaySurvivesForegroundReenableAndLocalChanges() {
        schedule.finish(0, 300, rateLimited = true)
        schedule.onForeground()
        schedule.requestSoon()
        assertFalse(schedule.canStart(299_999))
        assertFalse(schedule.due(299_999, 42))
        assertTrue(schedule.due(300_000, 42))
        assertTrue(schedule.canStart(300_000))
    }

    @Test fun uploadsOnlyAcknowledgeTheRevisionTheyStartedWith() {
        schedule.progressUploaded(8)
        schedule.finish(1000, null, rateLimited = false)
        assertFalse(schedule.due(5999, 9))
        assertTrue(schedule.due(6000, 9))
        assertFalse(schedule.due(6000, 8))
        schedule.onForeground()
        assertTrue(schedule.due(6000, 8))
    }

    @Test fun deferredRetrySurvivesForegroundAndHasBoundedFallback() {
        schedule.finish(10, 60, rateLimited = false)
        schedule.onForeground()
        assertFalse(schedule.due(60_009, 0))
        assertTrue(schedule.due(60_010, 0))
        schedule.finish(100, null, rateLimited = true)
        assertFalse(schedule.canStart(900_099))
        assertTrue(schedule.canStart(900_100))
        schedule.finish(100, Long.MAX_VALUE, rateLimited = true)
        assertTrue(schedule.canStart(86_400_100))
    }
}
