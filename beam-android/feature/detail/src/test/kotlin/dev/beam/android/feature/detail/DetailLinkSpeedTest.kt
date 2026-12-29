package dev.beam.android.feature.detail

import androidx.lifecycle.SavedStateHandle
import dev.beam.android.core.model.valueOrNull
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.RejectedSource
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.RejectionReason
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection

/** When a title's page learns the link's speed, and what it does with it. */
@OptIn(ExperimentalCoroutinesApi::class)
class DetailLinkSpeedTest {
    private val dispatcher = StandardTestDispatcher()

    private val network = FakeNetwork()
    private val playback =
        FakePlaybackRepository().apply {
            sourceList = listOf(Fixtures.source(fileId = UHD), Fixtures.source(fileId = HD))
            selection = choice(UHD, HD, RejectionCause.NotBestMatch, linkBps = null)
            measuredSelection = choice(HD, UHD, RejectionCause.ExceedsLink(40_000_000uL), linkBps = SPEED)
            measuredBps = SPEED
        }

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `the page is up with a choice before the link is measured, and chooses again after`() =
        runTest {
            playback.measureHold = CompletableDeferred()
            val model = opened()
            testScheduler.advanceUntilIdle()

            assertEquals(UHD, model.chosen())
            assertEquals(listOf(FakeNetwork.WIFI.id), playback.measurements)

            playback.measureHold!!.complete(Unit)
            testScheduler.advanceUntilIdle()

            assertEquals(HD, model.chosen())
            assertEquals(listOf(MEDIA_ID to null, MEDIA_ID to SPEED), playback.selectionRequests)
        }

    @Test
    fun `a speed known already is used from the start, metered or not, and not measured again`() =
        runTest {
            for (over in listOf(FakeNetwork.WIFI, FakeNetwork.CELLULAR)) {
                network.network.value = over
                playback.linkSpeeds[over.id] = SPEED
                playback.selectionRequests.clear()

                val model = opened()
                testScheduler.advanceUntilIdle()

                assertEquals(HD, model.chosen())
                assertEquals(listOf<Pair<String, ULong?>>(MEDIA_ID to SPEED), playback.selectionRequests)
                assertFalse(model.shown().offersMeasuring)
            }
            assertTrue(playback.measurements.isEmpty())
        }

    @Test
    fun `a metered link is measured only once the viewer allows it`() =
        runTest {
            network.network.value = FakeNetwork.CELLULAR
            val model = opened()
            testScheduler.advanceUntilIdle()

            assertTrue(playback.measurements.isEmpty())
            assertTrue(model.shown().offersMeasuring)
            assertEquals(UHD, model.chosen())

            model.measureLink()
            assertTrue(model.shown().isMeasuring)
            testScheduler.advanceUntilIdle()

            assertEquals(listOf(FakeNetwork.CELLULAR.id), playback.measurements)
            assertEquals(HD, model.chosen())
            assertFalse(model.shown().offersMeasuring)
            assertFalse(model.shown().isMeasuring)
        }

    @Test
    fun `a measurement that finds nothing leaves the choice, and may be asked for again`() =
        runTest {
            network.network.value = FakeNetwork.CELLULAR
            playback.measuredBps = null
            val model = opened()
            testScheduler.advanceUntilIdle()

            model.measureLink()
            testScheduler.advanceUntilIdle()

            assertEquals(UHD, model.chosen())
            assertTrue(model.shown().offersMeasuring)
            assertFalse(model.shown().isMeasuring)
        }

    @Test
    fun `with one version that plays here there is nothing to measure for`() =
        runTest {
            playback.selection =
                choice(UHD, HD, RejectionCause.VideoCodecUnsupported("VC1"), linkBps = null)
            for (over in listOf(FakeNetwork.WIFI, FakeNetwork.CELLULAR)) {
                network.network.value = over
                val model = opened()
                testScheduler.advanceUntilIdle()

                assertFalse(model.shown().offersMeasuring)
            }
            assertTrue(playback.measurements.isEmpty())
        }

    @Test
    fun `a film that starts has the link to itself`() =
        runTest {
            playback.measureHold = CompletableDeferred()
            val model = opened()
            testScheduler.advanceUntilIdle()

            model.onHidden()
            playback.measureHold!!.complete(Unit)
            testScheduler.advanceUntilIdle()

            assertTrue("the measurement was cut off", playback.linkSpeeds.isEmpty())
            assertEquals(UHD, model.chosen())
        }

    private fun opened() =
        DetailViewModel(
            FakeCatalogRepository().apply { details[MEDIA_ID] = Fixtures.movieDetail() },
            playback,
            FakeDownloadRepository(),
            FakePreferencesRepository(),
            FakeServerRepository(listOf(Fixtures.server()), restored = true),
            network,
            SavedStateHandle(mapOf("mediaId" to MEDIA_ID)),
        )

    private fun DetailViewModel.shown() = state.value.valueOrNull!!

    private fun DetailViewModel.chosen() = shown().selection?.source?.fileId

    private fun choice(
        chosen: String,
        other: String,
        why: RejectionCause,
        linkBps: ULong?,
    ) = SourceSelection(
        source = Fixtures.source(fileId = chosen),
        playability = Playability.Hardware,
        audioTrackIndex = null,
        reason = SelectionReason.Highest,
        rejected = listOf(RejectedSource(other, RejectionReason.EXCLUDED_BY_POLICY, why, detail = "")),
        linkBps = linkBps,
    )

    private companion object {
        const val MEDIA_ID = "media-1"
        const val UHD = "uhd"
        const val HD = "hd"
        const val SPEED = 24_000_000uL
    }
}
