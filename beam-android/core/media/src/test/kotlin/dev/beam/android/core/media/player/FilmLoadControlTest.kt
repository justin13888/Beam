// Media3's load control is @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.analytics.PlayerId
import androidx.media3.exoplayer.source.MediaSource
import androidx.media3.exoplayer.source.SinglePeriodTimeline
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/** How far ahead ExoPlayer is let read, by the core's own figures. */
@RunWith(RobolectricTestRunner::class)
class FilmLoadControlTest {
    private val control = FilmLoadControl(MEMORY).apply { onPrepared(PlayerId.UNSET) }

    @Test
    fun `reading stops at the seconds the core names for the connection`() {
        for (isMetered in listOf(false, true)) {
            control.sizeFor(averageBps = 4_000_000uL, isMetered)
            val aheadMs = control.goal.aheadMs.toLong()

            assertTrue("metered $isMetered", control.shouldContinueLoading(with(aheadMs - 1L)))
            assertFalse("metered $isMetered", control.shouldContinueLoading(with(aheadMs)))
        }
    }

    @Test
    fun `reading stops at the bytes the core names`() {
        control.sizeFor(averageBps = null, isMetered = false)
        val allocator = control.getAllocator(PlayerId.UNSET)
        while (allocator.totalBytesAllocated < control.goal.aheadBytes.toLong()) {
            assertTrue(control.shouldContinueLoading(with(5_000L)))
            allocator.allocate()
        }

        assertFalse(control.shouldContinueLoading(with(5_000L)))
    }

    @Test
    fun `a file whose goal is shorter than playback waits for is read until it can start`() {
        control.sizeFor(averageBps = 400_000_000uL, isMetered = false)
        val aheadMs = control.goal.aheadMs.toLong()
        assertFalse("not enough to go on after a stall", control.shouldStartPlayback(with(aheadMs)))

        assertTrue("so more is read", control.shouldContinueLoading(with(aheadMs)))
    }

    private fun with(bufferedMs: Long) =
        LoadControl.Parameters(
            PlayerId.UNSET,
            TIMELINE,
            MediaSource.MediaPeriodId(TIMELINE.getUidOfPeriod(0)),
            0L,
            bufferedMs * 1_000L,
            1f,
            true,
            true,
            C.TIME_UNSET,
            C.TIME_UNSET,
        )

    private companion object {
        val TIMELINE =
            SinglePeriodTimeline(
                C.TIME_UNSET,
                false,
                false,
                false,
                null,
                MediaItem.fromUri("https://beam.test/film.mkv"),
            )
        const val MEMORY = 256L * 1024L * 1024L
    }
}
