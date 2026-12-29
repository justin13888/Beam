package dev.beam.android.feature.player

import android.graphics.Bitmap
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTouchInput
import androidx.test.core.app.ApplicationProvider
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.Uri
import coil3.annotation.DelicateCoilApi
import coil3.asImage
import coil3.decode.DataSource
import coil3.fetch.Fetcher
import coil3.fetch.ImageFetchResult
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.screenReaderOrder
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.Chapter
import uniffi.beam_client_core.MarkerKind
import uniffi.beam_client_core.SkipOffer
import uniffi.beam_client_core.Trickplay
import kotlin.coroutines.EmptyCoroutineContext

/** What a file carries besides its picture, on the player's controls: chapters, skips and scrub previews. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class PlayerExtrasScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    /** Every sheet fetched, in order; one read back from memory is not fetched. */
    private val fetched = mutableListOf<String>()

    /** The player's controls, with an image loader that has every sheet, as the app's has the server's. */
    @OptIn(DelicateCoilApi::class)
    private fun show(state: PlayerScreenState) {
        composeRule.setScreen { Controls(state) }
        val sheets =
            Fetcher.Factory<Uri> { data, _, _ ->
                Fetcher {
                    fetched += data.toString()
                    ImageFetchResult(
                        image = Bitmap.createBitmap(640, 360, Bitmap.Config.ARGB_8888).asImage(),
                        isSampled = false,
                        dataSource = DataSource.NETWORK,
                    )
                }
            }
        SingletonImageLoader.setUnsafe(
            ImageLoader
                .Builder(ApplicationProvider.getApplicationContext())
                .components { add(sheets) }
                // On the thread that asked, so a sheet is here once the screen is idle.
                .interceptorCoroutineContext(EmptyCoroutineContext)
                .fetcherCoroutineContext(EmptyCoroutineContext)
                .build(),
        )
        composeRule.waitForIdle()
    }

    /** Take hold of the seek bar in the middle, or go on holding it, and move to [fraction] of the way. */
    private fun scrubTo(
        fraction: Float,
        isHeld: Boolean = true,
    ) {
        composeRule.onNodeWithContentDescription("Playback position").performTouchInput {
            if (!isHeld) down(center)
            moveTo(percentOffset(fraction, 0.5f))
        }
        composeRule.waitForIdle()
    }

    @Test
    fun `sheets are fetched once the viewer scrubs, each once, and only those looked at`() {
        show(withExtras)
        assertTrue("before scrubbing: $fetched", fetched.isEmpty())

        scrubTo(0.1f, isHeld = false)
        assertEquals(listOf(sheet(0)), fetched)

        // Into the last quarter, and back again.
        scrubTo(0.95f)
        scrubTo(0.1f)
        assertEquals(listOf(sheet(0), sheet(3)), fetched)
    }

    @Test
    fun `scrubbing a file with no sheets says the time and fetches nothing`() {
        show(withExtras.playing(trickplay = null))

        scrubTo(0.75f, isHeld = false)

        val time = composeRule.onNodeWithContentDescription("Playback position").fetchSemanticsNode()
        val shown = time.config[SemanticsProperties.StateDescription]
        assertTrue(shown, shown.startsWith("1:") && shown.endsWith("Chapter 2"))
        assertTrue(fetched.isEmpty())
    }

    @Test
    fun `the skip button, the chapter and the television are read in their places`() {
        composeRule.setScreen { Controls(withExtras.copy(playback = withExtras.playback.copy(castingTo = "Den"))) }

        val expected =
            listOf("Close the player", "Playing on Den", "Skip intro", "Back 10 seconds", "Playback position")
        assertEquals(expected, composeRule.screenReaderOrder().filter { it in expected })
        composeRule.assertAccessible()
    }

    @Test
    fun `chapter marks and the skip button at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Controls() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/player-skip-font-scale-2.png")
    }

    @Test
    fun `the chapters are listed by title, or by number where they have none`() {
        val chosen = mutableListOf<Long>()
        composeRule.setScreen {
            PlayerSettingsContent(
                playback = withExtras.playback,
                sources = emptyList(),
                onSubtitle = {},
                onAudio = {},
                onSource = {},
                onSpeed = {},
                onChapter = { chosen += it.startMs },
                onOpenElsewhere = {},
            )
        }

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Open in another player"))
        composeRule.onNodeWithText("Arrival day").assertExists()
        composeRule.onNodeWithText("Chapter 2").performClick()
        assertEquals(listOf(DURATION_MS / 2), chosen)
        composeRule.assertAccessible()
    }

    @Composable
    private fun Controls(state: PlayerScreenState = withExtras) {
        Box(modifier = Modifier.fillMaxSize().background(Color.Black)) {
            PlayerControls(
                state = state,
                onTogglePlayPause = {},
                onSeek = {},
                onRewind = {},
                onFastForward = {},
                onOpenSettings = {},
                onClose = {},
                onPlayNext = {},
                onDismissNext = {},
                onUndoDowngrade = {},
            )
        }
    }

    /** Four sheets of four pictures over the film, and two chapters, with the intro playing. */
    private val withExtras =
        playerIn(ScreenState.Content)
            .copy(
                skip = SkipOffer(kind = MarkerKind.INTRO, endMs = 90_000, reachesEnd = false, isAutomatic = false),
            ).playing(
                Trickplay(
                    intervalMs = (DURATION_MS / 16).toUInt(),
                    tileWidth = 320u,
                    tileHeight = 180u,
                    columns = 2u,
                    rows = 2u,
                    tileCount = 16u,
                    sheetUrls = List(4, ::sheet),
                ),
            )

    private fun PlayerScreenState.playing(trickplay: Trickplay?): PlayerScreenState =
        copy(
            playback =
                playback.copy(
                    durationMs = DURATION_MS,
                    partIndex = 0,
                    partCount = 1,
                    parts =
                        listOf(
                            Fixtures.part().copy(
                                chapters =
                                    listOf(
                                        Chapter(startMs = 0, endMs = DURATION_MS / 2, title = "Arrival day"),
                                        Chapter(startMs = DURATION_MS / 2, endMs = DURATION_MS, title = null),
                                    ),
                                trickplay = trickplay,
                            ),
                        ),
                ),
        )

    private companion object {
        const val DURATION_MS = 6_400_000L

        fun sheet(index: Int) = "https://beam.test/v1/files/file-1/trickplay/$index"
    }
}
