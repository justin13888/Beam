// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.test.utils.TestExoPlayerBuilder
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem
import uniffi.beam_client_core.RebufferMonitorInterface

/** What the player says when a stream stops because the server cannot be reached. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class ExoBeamPlayerConnectionTest {
    private val exoPlayer: ExoPlayer = TestExoPlayerBuilder(RuntimeEnvironment.getApplication()).build()
    private val playback = FakePlaybackRepository()

    @get:Rule val downloads = DownloadCacheRule()

    @After
    fun tearDown() {
        exoPlayer.release()
    }

    private fun player(scope: TestScope) =
        ExoBeamPlayer(
            context = RuntimeEnvironment.getApplication(),
            exoPlayer = exoPlayer,
            repository = playback,
            telemetry = FakeTelemetryRepository(),
            clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
            downloadCache = downloads.cache,
            completedDownloads = { null },
            scope = scope,
            rebuffers = NeverSustained,
        )

    @Test
    fun `a stream lost over the client certificate says so`() =
        runTest {
            val scope = TestScope(testScheduler)
            val player = player(scope)
            player.play(REQUEST)
            scope.runCurrent()
            val refusal = BeamException.ClientCertificateRejected("beam.test", ClientCertificateProblem.Unavailable)
            playback.unreachableBecause = refusal

            player.onPlayerError(LOST)
            scope.runCurrent()

            assertEquals(
                refusal.toFailure().message,
                player.state.value.error!!
                    .message,
            )
            player.stop()
        }

    @Test
    fun `a stream lost for any other reason keeps its own message`() =
        runTest {
            val scope = TestScope(testScheduler)
            val player = player(scope)
            player.play(REQUEST)
            scope.runCurrent()
            playback.unreachableBecause = BeamException.Network("the server went away", true)

            player.onPlayerError(LOST)
            val shown = player.state.value.error
            scope.runCurrent()

            assertNotNull(shown)
            assertEquals(shown, player.state.value.error)
            player.stop()
        }

    /** A monitor that never judges rebuffering sustained; the rule is the core's, tested there. */
    private object NeverSustained : RebufferMonitorInterface {
        override fun stallStarted(nowMs: ULong): Boolean = false

        override fun stallEnded(nowMs: ULong): Boolean = false

        override fun poll(nowMs: ULong): Boolean = false

        override fun reset() = Unit
    }

    private companion object {
        val LOST = PlaybackException("lost", null, PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED)
        val REQUEST =
            PlaybackRequest(mediaId = "movie-1", fileId = "file-1", title = "Le Samourai", durationSecs = 3_000.0)
    }
}
