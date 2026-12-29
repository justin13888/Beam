package dev.beam.android.feature.player

import android.content.Intent
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import uniffi.beam_client_core.BeamException

/** What leaves the app when a film is opened in another one. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class ExternalPlaybackTest {
    private val player = FakeBeamPlayer()
    private val playback = FakePlaybackRepository()

    @Before
    fun setUp() = Dispatchers.setMain(StandardTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `the other app is given a grant to the part playing, and never the session`() =
        runTest {
            val model = viewModel(player = player, playback = playback)
            model.start(request())
            testScheduler.advanceUntilIdle()
            player.load(listOf(Fixtures.part("file-1"), Fixtures.part("file-1b")), 3_000_000L, partIndex = 1)
            player.reach(600_000)

            model.openElsewhere()
            testScheduler.advanceUntilIdle()

            val intent = checkNotNull(model.state.value.elsewhere).intent()
            assertEquals(Intent.ACTION_VIEW, intent.action)
            assertEquals("https://beam.test/v1/files/file-1b/stream?grant=grant-1", intent.dataString)
            assertEquals(600_000, intent.getIntExtra("position", 0))
            // Every address, header and extra there is, written out.
            val sent = intent.toUri(Intent.URI_INTENT_SCHEME)
            assertFalse(sent, sent.contains("cookie", ignoreCase = true) || "beam_session" in sent)
            assertFalse("two films at once", player.state.value.isPlaying)

            model.onOpenedElsewhere()
            assertNull("opened once", model.state.value.elsewhere)
        }

    @Test
    fun `without a grant nothing is opened, the reason is said, and the film plays on`() =
        runTest {
            val model = viewModel(player = player, playback = playback)
            model.start(request())
            testScheduler.advanceUntilIdle()
            playback.grantFailure = BeamException.Network("connection refused", retryable = true)

            model.openElsewhere()
            testScheduler.advanceUntilIdle()

            assertNull(model.state.value.elsewhere)
            assertNotNull(model.state.value.elsewhereFailure)
            assertEquals(true, player.state.value.isPlaying)
        }
}
