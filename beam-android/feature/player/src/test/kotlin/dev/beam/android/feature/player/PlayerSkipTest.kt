package dev.beam.android.feature.player

import dev.beam.android.core.model.SkipChoice
import dev.beam.android.core.model.SkipPreferences
import dev.beam.android.core.model.UserPreferences
import dev.beam.android.core.testing.FakeCatalogRepository
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.MarkerKind
import uniffi.beam_client_core.PlaybackMarker
import uniffi.beam_client_core.PlaybackPart

/**
 * Skipping, from the viewer's side of the player. Which span is on offer where
 * is the core's to decide and is tested there; this is what becomes of it.
 */
@OptIn(ExperimentalCoroutinesApi::class)
class PlayerSkipTest {
    private val player = FakeBeamPlayer()

    @Before
    fun setUp() = Dispatchers.setMain(StandardTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `the button names what is playing, and skipping lands at its end`() =
        playing(INTRO) { model ->
            assertNull("before it", model.state.value.skipLabel())

            at(20_000)
            assertEquals(R.string.player_skip_intro, model.state.value.skipLabel())

            model.skip()
            testScheduler.advanceUntilIdle()
            assertEquals(listOf(60_000L), player.seeks)
            assertNull("and it is gone", model.state.value.skipLabel())
        }

    @Test
    fun `a recap that runs into the intro is one skip`() =
        playing(marker(MarkerKind.RECAP, 0, 20_000), INTRO) { model ->
            at(5_000)
            assertEquals(R.string.player_skip_recap, model.state.value.skipLabel())

            model.skip()
            assertEquals(listOf(60_000L), player.seeks)
        }

    @Test
    fun `a kind set to skip itself does when the film reaches it, and not when the viewer goes to it`() =
        playing(INTRO, skips = SkipPreferences(intro = SkipChoice.Automatic)) { model ->
            at(17_000)
            at(20_500)
            assertEquals(listOf(60_000L), player.seeks)

            // Back into the middle of it, on purpose.
            at(30_000)
            at(30_500)
            assertEquals("left alone", listOf(60_000L), player.seeks)
            assertEquals(R.string.player_skip_intro, model.state.value.skipLabel())
        }

    @Test
    fun `a file that opens on its titles was not sought to`() =
        playing(marker(MarkerKind.INTRO, 0, 60_000), skips = SkipPreferences(intro = SkipChoice.Automatic)) {
            assertEquals(listOf(60_000L), player.seeks)
        }

    @Test
    fun `a kind set to nothing is played like the rest`() =
        playing(INTRO, skips = SkipPreferences(intro = SkipChoice.Nothing)) { model ->
            at(30_000)

            assertNull(model.state.value.skipLabel())
            assertTrue(player.seeks.isEmpty())
        }

    @Test
    fun `credits with nothing after them offer the next episode, and it plays once`() =
        playing(CREDITS) { model ->
            at(2_900_000)
            assertEquals(R.string.player_next_episode, model.state.value.skipLabel())

            model.skip()
            // The end this one is taken to arrives while the next is loading.
            player.finish()
            testScheduler.advanceUntilIdle()

            assertEquals("the end, which counts it as watched", listOf(PART_MS), player.seeks)
            assertEquals(listOf("file-1", "file-2"), player.played.map { it.fileId })
        }

    @Test
    fun `credits of a last episode are skipped to the end`() =
        playing(CREDITS, hasNext = false) { model ->
            at(2_900_000)
            assertEquals(R.string.player_skip_credits, model.state.value.skipLabel())

            model.skip()
            testScheduler.advanceUntilIdle()
            assertEquals(listOf(PART_MS), player.seeks)
            assertEquals(1, player.played.size)
        }

    @Test
    fun `credits of a part with another after it lead into that part`() =
        playing(CREDITS, laterParts = listOf(Fixtures.part("file-1b"))) { model ->
            at(2_900_000)
            assertEquals(R.string.player_skip_credits, model.state.value.skipLabel())

            model.skip()
            testScheduler.advanceUntilIdle()
            assertEquals("the player moves on from the end by itself", listOf(PART_MS), player.seeks)
            assertEquals(1, player.played.size)
        }

    @Test
    fun `credits that skip themselves leave the next episode to its own setting`() =
        playing(CREDITS, skips = SkipPreferences(credits = SkipChoice.Automatic), autoPlayNext = false) { model ->
            at(2_799_000)
            at(2_801_000)
            assertEquals(listOf(PART_MS), player.seeks)

            player.finish()
            testScheduler.advanceUntilIdle()
            assertTrue(model.state.value.isOfferingNext)
            assertEquals(1, player.played.size)
        }

    @Test
    fun `a chapter chosen from the list closes it and goes there`() =
        playing { model ->
            model.setSettingsOpen(true)

            model.seekToChapter(Chapter(startMs = 90_000, endMs = 120_000, title = "Landing"))
            testScheduler.advanceUntilIdle()

            assertEquals(listOf(90_000L), player.seeks)
            assertEquals(false, model.state.value.isSettingsOpen)
        }

    /** The film goes on to [positionMs], as far as the screen is told. */
    private fun TestScope.at(positionMs: Long) {
        player.reach(positionMs)
        testScheduler.advanceUntilIdle()
    }

    private fun playing(
        vararg markers: PlaybackMarker,
        skips: SkipPreferences = SkipPreferences(),
        hasNext: Boolean = true,
        autoPlayNext: Boolean = true,
        laterParts: List<PlaybackPart> = emptyList(),
        body: TestScope.(PlayerViewModel) -> Unit,
    ) = runTest {
        val model =
            viewModel(
                player = player,
                catalog =
                    FakeCatalogRepository().apply {
                        nextEpisode = if (hasNext) Fixtures.episode(id = "episode-2", fileId = "file-2") else null
                    },
                preferences = FakePreferencesRepository(UserPreferences(autoPlayNext = autoPlayNext, skips = skips)),
            )
        testScheduler.advanceUntilIdle()
        model.start(request())
        testScheduler.advanceUntilIdle()
        player.load(listOf(Fixtures.part("file-1").copy(markers = markers.toList())) + laterParts, PART_MS)
        testScheduler.advanceUntilIdle()
        body(model)
    }

    private companion object {
        const val PART_MS = 3_000_000L

        fun marker(
            kind: MarkerKind,
            startMs: Long,
            endMs: Long,
        ) = PlaybackMarker(kind = kind, startMs = startMs, endMs = endMs)

        val INTRO = marker(MarkerKind.INTRO, 20_000, 60_000)
        val CREDITS = marker(MarkerKind.CREDITS, 2_800_000, 2_998_000)
    }
}
