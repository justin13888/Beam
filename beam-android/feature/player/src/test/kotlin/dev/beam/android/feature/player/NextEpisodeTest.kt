package dev.beam.android.feature.player

import dev.beam.android.core.media.player.PlaybackInterruption
import dev.beam.android.core.model.UserPreferences
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection

/** The next episode made ready while this one ends, and dropped when it is not to follow. */
@OptIn(ExperimentalCoroutinesApi::class)
class NextEpisodeTest {
    private val dispatcher = StandardTestDispatcher()

    private var player = FakeBeamPlayer()
    private val network = FakeNetwork()
    private val playback =
        FakePlaybackRepository().apply {
            // A whole episode ago.
            oldLinkSpeeds[FakeNetwork.WIFI.id] = 24_000_000uL
            selection =
                SourceSelection(
                    source = Fixtures.source(fileId = BEST),
                    playability = Playability.Hardware,
                    audioTrackIndex = null,
                    reason = SelectionReason.Highest,
                    rejected = emptyList(),
                )
        }

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `it is chosen near the end, read once this one is all here, and played as chosen`() =
        runTest {
            started()
            at(LENGTH / 2, bufferedToMs = LENGTH)
            assertTrue(playback.selectionRequests.isEmpty())

            at(LENGTH - 60_000L, bufferedToMs = LENGTH - 30_000L)
            assertEquals(listOf("episode-2" to 24_000_000uL), playback.selectionRequests)
            assertTrue(player.openingsRead.isEmpty())

            at(LENGTH - 40_000L, bufferedToMs = LENGTH)
            at(LENGTH - 39_000L, bufferedToMs = LENGTH)
            assertEquals("once", listOf("episode-2" to BEST), player.openingsRead)
            assertTrue("nothing was played, so nothing is reported", playback.reportedProgress.isEmpty())
            assertEquals(listOf("file-1"), player.played.map { it.fileId })

            player.finish()
            testScheduler.advanceUntilIdle()
            assertEquals(listOf("file-1", BEST), player.played.map { it.fileId })
            assertEquals("the choice made is the one played", 1, playback.selectionRequests.size)
        }

    @Test
    fun `it is dropped as soon as it is not to follow`() =
        runTest {
            val reasons: Map<String, (PlayerViewModel) -> Unit> =
                mapOf(
                    "turned down" to { it.dismissUpNext() },
                    "seeked back" to { player.playTo(60_000L, LENGTH, LENGTH) },
                    "metered" to { network.network.value = FakeNetwork.CELLULAR },
                    "offline" to { network.network.value = null },
                    "struggling" to { player.interrupt(PlaybackInterruption.Reconnecting) },
                )
            for ((reason, happen) in reasons) {
                network.network.value = FakeNetwork.WIFI
                player = FakeBeamPlayer()
                player.openingHold = CompletableDeferred()
                val model = started()
                at(LENGTH - 40_000L, bufferedToMs = LENGTH)
                assertEquals(reason, 1, player.openingsRead.size)

                happen(model)
                testScheduler.advanceUntilIdle()

                assertEquals(reason, listOf(BEST), player.openingsDropped)
            }
        }

    @Test
    fun `nothing is made ready with autoplay off`() =
        runTest {
            started(autoPlayNext = false)
            at(LENGTH - 40_000L, bufferedToMs = LENGTH)

            assertTrue(playback.selectionRequests.isEmpty())
            assertTrue(player.openingsRead.isEmpty())
        }

    @Test
    fun `the server's choice plays where the versions cannot be listed, or it is on the device`() =
        runTest {
            playback.failWith = BeamException.Network("offline", retryable = true)
            started()
            player.finish()
            testScheduler.advanceUntilIdle()
            assertEquals("file-2", player.played.last().fileId)

            playback.failWith = null
            player.onDevice += "file-2"
            started()
            player.finish()
            testScheduler.advanceUntilIdle()
            assertEquals("file-2", player.played.last().fileId)
        }

    private fun TestScope.started(autoPlayNext: Boolean = true): PlayerViewModel {
        val model =
            viewModel(
                player = player,
                playback = playback,
                network = network,
                preferences = FakePreferencesRepository(UserPreferences(autoPlayNext = autoPlayNext)),
            )
        testScheduler.advanceUntilIdle()
        model.start(request())
        testScheduler.advanceUntilIdle()
        return model
    }

    private fun TestScope.at(
        positionMs: Long,
        bufferedToMs: Long,
    ) {
        player.playTo(positionMs, LENGTH, bufferedToMs)
        testScheduler.advanceUntilIdle()
    }

    private companion object {
        const val LENGTH = 1_200_000L
        const val BEST = "file-2-best"
    }
}
