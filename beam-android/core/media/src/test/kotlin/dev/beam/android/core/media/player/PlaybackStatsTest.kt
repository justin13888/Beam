// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.util.UnstableApi
import androidx.media3.test.utils.TestExoPlayerBuilder
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

/**
 * What is gathered from a real player's own announcements. No media is decoded
 * on the JVM, so its analytics are told what a device's decoders would tell them.
 */
@RunWith(RobolectricTestRunner::class)
class PlaybackStatsTest {
    private val exoPlayer = TestExoPlayerBuilder(RuntimeEnvironment.getApplication()).build()
    private val collector = PlaybackStatsCollector(exoPlayer)

    @After
    fun tearDown() = exoPlayer.release()

    @Test
    fun `the decoders are the ones in use`() {
        exoPlayer.analyticsCollector.onVideoDecoderInitialized("c2.qti.avc.decoder", 0L, 0L)
        exoPlayer.analyticsCollector.onAudioDecoderInitialized("c2.android.aac.decoder", 0L, 0L)
        assertEquals("c2.qti.avc.decoder", collector.read().videoDecoder)
        assertEquals("c2.android.aac.decoder", collector.read().audioDecoder)

        exoPlayer.analyticsCollector.onVideoDecoderReleased("c2.qti.avc.decoder")
        exoPlayer.analyticsCollector.onAudioDecoderReleased("c2.android.aac.decoder")
        assertNull(collector.read().videoDecoder)
        assertNull(collector.read().audioDecoder)
    }

    @Test
    fun `the connection is unknown until something has come over it`() {
        assertNull(collector.read().connectionBitsPerSecond)

        exoPlayer.analyticsCollector.onBandwidthSample(100, 1_000_000L, 45_000_000L)

        assertEquals(45_000_000L, collector.read().connectionBitsPerSecond)
    }

    @Test
    fun `stalls add up, and start again with another file`() {
        collector.onStalled(1_500L)
        collector.onStalled(500L)
        assertEquals(2, collector.read().stallCount)
        assertEquals(2_000L, collector.read().stalledMs)

        collector.onFileChanged()

        assertEquals(0, collector.read().stallCount)
        assertEquals(0L, collector.read().stalledMs)
    }
}
