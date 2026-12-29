package dev.beam.android.feature.player

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackInterruption
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.screenReaderOrder
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The player's controls and its settings sheet, put through the screen checks.
 *
 * The controls are drawn over black, as [PlayerRoute] draws them: the video
 * surface is a platform view a JVM test cannot render, and black is what is
 * behind the controls before the first frame and in every letterbox.
 *
 * The controls' own references are [PlayerScreenshotTest]'s; the up-next
 * prompt's and the settings sheet's are here.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class PlayerScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `the player controls pass the accessibility checks`() {
        composeRule.setScreen { Controls() }

        composeRule.assertAccessible()
    }

    @Test
    fun `the player controls pass the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Controls() }

        composeRule.assertAccessible()
    }

    @Test
    fun `the up-next prompt and a downgrade notice pass the accessibility checks`() {
        composeRule.setScreen { Controls(state = withEverything) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the up-next prompt and a downgrade notice at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Controls(state = withEverything) }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/player-up-next-font-scale-2.png")
    }

    @Test
    fun `the stats pass the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Controls(state = playing.copy(isStatsOpen = true)) }

        composeRule.onNodeWithText("Dropped frames").assertExists()
        composeRule.assertAccessible()
    }

    @Test
    fun `a screen reader reads the controls in order, not corner to corner`() {
        composeRule.setScreen { Controls(state = withEverything) }

        val read = composeRule.screenReaderOrder()

        // Laid out, settings shares the top edge with close and would be read
        // second, and the up-next card above the seek bar would come before it.
        val expected =
            listOf(
                "Close the player",
                "Part 1 of 2",
                DOWNGRADE,
                "Undo",
                "Back 10 seconds",
                "Pause",
                "Forward 30 seconds",
                "Playback position",
                "Up next",
                "Return",
                "Not now",
                "Play Return",
                "Playback settings",
            )
        assertEquals(expected, read.filter { it in expected })
    }

    @Test
    fun `a playback failure is read before the controls`() {
        composeRule.setScreen {
            Controls(
                state =
                    playing.copy(
                        playback =
                            playing.playback.copy(
                                error =
                                    PlaybackFailure(
                                        message = FAILURE.verbatim(),
                                        isRetryable = false,
                                        suggestsAnotherSource = true,
                                    ),
                            ),
                    ),
            )
        }

        val read = composeRule.screenReaderOrder()

        assertEquals(listOf(FAILURE, "Choose another source", "Copy report", "Close the player"), read.take(4))
    }

    @Test
    fun `a playback failure takes the place of the transport controls`() {
        composeRule.setScreen {
            Controls(
                state =
                    playing.copy(
                        playback =
                            playing.playback.copy(
                                error = PlaybackFailure(message = FAILURE.verbatim(), isRetryable = true),
                            ),
                    ),
            )
        }

        val read = composeRule.screenReaderOrder()

        // Drawn, the row sat under the message in the centre of the screen.
        assertEquals(emptyList<String>(), read.filter { it in TRANSPORT })
        assertEquals(true, FAILURE in read)
    }

    @Test
    fun `what the player is waiting for is said over the picture`() {
        val notices =
            mapOf(
                PlaybackInterruption.Reconnecting to "Reconnecting…",
                PlaybackInterruption.ServerUnreachable to "The server cannot be reached. Still trying…",
            )
        var shown by mutableStateOf(playing)
        composeRule.setScreen(fontScale = LargestFontScale) { Controls(shown) }
        for ((interruption, words) in notices) {
            shown = playing.copy(playback = playing.playback.copy(interruption = interruption))
            composeRule.waitForIdle()
            composeRule.onNodeWithText(words).assertIsDisplayed()
            composeRule.assertAccessible()
        }
    }

    @Test
    fun `the transport controls show while playback has not failed`() {
        composeRule.setScreen { Controls() }

        assertEquals(TRANSPORT, composeRule.screenReaderOrder().filter { it in TRANSPORT })
    }

    @Test
    fun `the player settings pass the accessibility checks`() {
        composeRule.setScreen { Settings() }

        composeRule.assertAccessible()
    }

    @Test
    fun `the player settings at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Settings() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/player-settings-font-scale-2.png")
    }

    @Composable
    private fun Settings() {
        PlayerSettingsContent(
            playback = playing.playback,
            sources =
                listOf(
                    Fixtures.source(fileId = "uhd"),
                    Fixtures.source(fileId = "hd", width = 1920u, height = 1080u),
                ),
            onSubtitle = {},
            onAudio = {},
            onSource = {},
            onSpeed = {},
        )
    }

    @Composable
    private fun Controls(state: PlayerScreenState = playing) {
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
                readStats = { PlaybackStats(droppedFrames = 3, totalFrames = 2_400) },
            )
        }
    }

    private val playing = playerIn(ScreenState.Content)

    /** Playing, with a downgrade notice and the up-next prompt both showing. */
    private val withEverything =
        playing.copy(
            upNext = Fixtures.episode(id = "episode-2", number = 2u, title = "Return"),
            isOfferingNext = true,
            downgrade = SourceDowngrade(message = DOWNGRADE.verbatim(), fromFileId = "uhd"),
        )

    private companion object {
        const val DOWNGRADE = "Switched to 1080p to stop the stalling"
        const val FAILURE = "This device cannot decode this file."
        val TRANSPORT = listOf("Back 10 seconds", "Pause", "Forward 30 seconds")
    }
}
