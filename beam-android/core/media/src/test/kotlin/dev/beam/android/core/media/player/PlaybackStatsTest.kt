// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.test.utils.FakeClock
import androidx.media3.test.utils.TestExoPlayerBuilder
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.SwitchTrigger

/**
 * What is gathered from a real player's own announcements. No media is decoded
 * on the JVM, so its analytics are told what a device's decoders would tell them.
 */
@RunWith(RobolectricTestRunner::class)
class PlaybackStatsTest {
    private val clock = FakeClock(0L)
    private val exoPlayer = TestExoPlayerBuilder(RuntimeEnvironment.getApplication()).setClock(clock).build()
    private val collector = PlaybackStatsCollector(exoPlayer)

    @get:Rule val downloads = DownloadCacheRule()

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

    @Test
    fun `the player counts a file's stalls, until another file opens`() =
        runTest {
            val scope = TestScope(testScheduler)
            val playback = FakePlaybackRepository()
            playback.plans["part-1"] = Fixtures.plan(listOf(Fixtures.part("part-1"), Fixtures.part("part-2")))
            playback.plans["whole"] = Fixtures.plan(listOf(Fixtures.part("whole")))
            val player = player(playback, scope)
            val request = PlaybackRequest(mediaId = "movie-1", fileId = "part-1", title = "Le Samourai")
            player.play(request)
            player.stall(1_500L)
            player.stall(500L)
            assertEquals(2 to 2_000L, player.stalls())

            player.play(request)
            assertEquals("the same file, loaded again", 2 to 2_000L, player.stalls())

            player.onMediaItemTransition(exoPlayer.getMediaItemAt(1), Player.MEDIA_ITEM_TRANSITION_REASON_AUTO)
            assertEquals("the next part", 0 to 0L, player.stalls())

            player.stall(700L)
            assertEquals(1 to 700L, player.stalls())
            player.switchSource("whole", SwitchTrigger.MANUAL)
            assertEquals("another version", 0 to 0L, player.stalls())
            player.stop()
        }

    private fun player(
        playback: FakePlaybackRepository,
        scope: TestScope,
    ) = ExoBeamPlayer(
        context = RuntimeEnvironment.getApplication(),
        exoPlayer = exoPlayer,
        repository = playback,
        telemetry = FakeTelemetryRepository(),
        clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
        downloadCache = downloads.cache,
        completedDownloads = { null },
        scope = scope,
        sessions = NoPlaybackSession,
        rebuffers = NeverSustained,
        network = FakeNetwork(),
        loadControl = FilmLoadControl(),
        openings = Openings(downloads.openings),
    )

    /** What ExoPlayer announces of a film that runs dry and picks up again. */
    private fun ExoBeamPlayer.stall(durationMs: Long) {
        onPlaybackStateChanged(Player.STATE_READY)
        onPlaybackStateChanged(Player.STATE_BUFFERING)
        clock.advanceTime(durationMs)
        onPlaybackStateChanged(Player.STATE_READY)
    }

    private fun ExoBeamPlayer.stalls() = stats()?.let { it.stallCount to it.stalledMs }
}
