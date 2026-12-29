package dev.beam.android.feature.player

import dev.beam.android.core.media.player.PlaybackHistory
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.StopCause

/** What a viewer copies to hand to whoever runs the server, which may end up in public. */
@OptIn(ExperimentalCoroutinesApi::class)
class PlayerReportTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `it says how playback went, and not what was played, from where, or by whom`() =
        runTest {
            val title = "Paris, Texas"
            val url = "https://media.example.org/v1/files/file-1/stream?grant=s3cret"
            val cookie = "beam_session=0paque"
            val player = FakeBeamPlayer().apply { history = PlaybackHistory(retries = 4, stopped = StopCause.REFUSED) }
            val playback =
                FakePlaybackRepository().apply {
                    sourceList = listOf(Fixtures.source(fileId = "file-1").copy(streamUrl = url))
                }
            val model = viewModel(player = player, playback = playback)
            testScheduler.advanceUntilIdle()
            model.start(
                PlaybackRequest(
                    mediaId = "media-1",
                    fileId = "file-1",
                    title = title,
                    artworkUrl = "https://media.example.org/art?session=$cookie",
                ),
            )
            testScheduler.advanceUntilIdle()

            val report = model.report(client = "Beam 1.2.3, Android 16")

            assertTrue(report, "Beam 1.2.3, Android 16" in report)
            assertTrue(report, "hevc" in report)
            assertTrue(report, "4" in report)
            for (secret in listOf(title, "example.org", "https", "s3cret", cookie, "0paque", "file-1", "media-1")) {
                assertFalse("$secret in $report", secret in report)
            }
        }
}
