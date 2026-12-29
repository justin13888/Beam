package dev.beam.android.feature.player

import androidx.activity.ComponentDialog
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.offlineFailure
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.shadows.ShadowDialog
import uniffi.beam_client_core.MarkerKind
import uniffi.beam_client_core.PlaybackMarker

/** The player on a television, driven by the remote's keys alone (#65). */
@OptIn(ExperimentalTestApi::class)
class PlayerRemoteTest : TelevisionPlayerTest() {
    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the controls open on pause, and the centre button pauses`() {
        play()
        control("Pause").assertIsFocused()
        // Before anything is pressed: a press leaves a ripple, which the
        // renderer animates by the host's clock.
        captureScreenRoboImage("src/test/screenshots/player-television.png")

        press(Key.DirectionCenter)

        assertFalse(player.state.value.isPlaying)
        control("Play").assertIsFocused()
    }

    @Test
    fun `over the bare picture the centre button brings the controls up and leaves the film playing`() {
        play()
        hideControls()

        press(Key.DirectionCenter)

        control("Pause").assertIsFocused()
        assertTrue(player.state.value.isPlaying)
    }

    @Test
    fun `over the bare picture an arrow seeks, and the next goes on seeking from the seek bar`() {
        play()
        player.showDuration(DURATION_MS)
        hideControls()

        press(Key.DirectionRight)
        assertEquals(listOf(30_000L), player.seeks)
        compose.onNodeWithContentDescription("Playback position").assertIsFocused()

        press(Key.DirectionRight)
        assertEquals("one more skip, from where the film is", 30_000.0, player.seeks.last().toDouble(), 100.0)
        assertEquals(2, player.seeks.size)
        press(Key.DirectionLeft)
        assertEquals("back by the shorter skip", 20_000.0, player.seeks.last().toDouble(), 100.0)
    }

    @Test
    fun `an arrow held on the seek bar seeks once, when it is let go`() {
        play()
        player.showDuration(DURATION_MS)
        hideControls()
        press(Key.DirectionRight)
        val before = player.seeks.size

        compose.onRoot().performKeyInput {
            keyDown(Key.DirectionRight)
            // Past the wait before a held key repeats, and several repeats on.
            advanceEventTime(1_000)
        }
        compose.waitForIdle()
        assertEquals("seeks while held", before, player.seeks.size)
        compose.onRoot().performKeyInput { keyUp(Key.DirectionRight) }
        compose.waitForIdle()

        assertEquals("seeks once let go", before + 1, player.seeks.size)
        assertTrue("it ran on while held", player.seeks.last() > 60_000L)
    }

    @Test
    fun `the media keys work whatever is on screen`() {
        play()
        press(Key.MediaPlayPause)
        assertFalse(player.state.value.isPlaying)
        press(Key.MediaPlay)
        assertTrue(player.state.value.isPlaying)
        hideControls()
        press(Key.MediaRewind)
        press(Key.MediaFastForward)
        assertEquals(listOf(-10_000L, 30_000L), player.seeks)
        press(Key.MediaPause)
        assertFalse(player.state.value.isPlaying)
    }

    @Test
    fun `the next key plays the next episode`() {
        play()
        press(Key.MediaNext)
        assertEquals("file-2", player.played.last().fileId)
    }

    @Test
    fun `holding the centre button over the bare picture only brings the controls up`() {
        play()
        hideControls()

        compose.onRoot().performKeyInput {
            keyDown(Key.DirectionCenter)
            // Past the wait before a held key repeats, and several repeats on.
            advanceEventTime(1_000)
        }
        compose.waitForIdle()
        control("Pause").assertIsFocused()
        compose.onRoot().performKeyInput {
            advanceEventTime(1_000)
            keyUp(Key.DirectionCenter)
        }
        compose.waitForIdle()
        assertTrue(player.state.value.isPlaying)

        press(Key.DirectionCenter)
        assertFalse("the next press is the button's", player.state.value.isPlaying)
    }

    @Test
    fun `each press keeps the controls up a while longer`() {
        play()
        compose.mainClock.advanceTimeBy(3_000)
        press(Key.DirectionUp)
        compose.mainClock.advanceTimeBy(3_000)
        control("Close the player").assertExists()

        compose.mainClock.advanceTimeBy(1_000)
        control("Close the player").assertDoesNotExist()
    }

    @Test
    fun `the settings open in full, the remote reaches the last of them, and back closes them`() {
        // By whichever end of the list is on screen: it scrolls.
        val settings =
            isRoot() and
                listOf("Subtitles", "Speed", "Open in another player")
                    .map { hasAnyDescendant(hasText(it)) }
                    .reduce { any, next -> any or next }
        play()
        press(Key.DirectionUp)
        press(Key.DirectionRight)
        control("Playback settings").assertIsFocused()

        press(Key.DirectionCenter)
        compose.onNode(hasText("Off") and hasClickAction()).assertIsFocused()
        // What a scroll inside the sheet would otherwise do on a device, where
        // it stops the sheet half open (see BeamBottomSheet).
        compose.onNodeWithText("Subtitles").performTouchInput { swipeDown(endY = bottom + 2_000f) }
        compose.waitForIdle()
        compose.onNodeWithText("Subtitles").assertIsDisplayed()

        repeat(PLAYBACK_SPEEDS.size) { press(Key.DirectionDown, on = settings) }
        compose.onNodeWithText("${PLAYBACK_SPEEDS.last()}x").assertIsFocused().assertIsDisplayed()
        press(Key.DirectionDown, on = settings)
        compose.onNodeWithText("Open in another player").assertIsFocused().assertIsDisplayed()
        press(Key.DirectionDown, on = settings)
        compose.onNodeWithText("Stats for nerds").assertIsFocused().assertIsDisplayed()

        // The sheet is a window of its own, and back goes to it.
        compose.runOnUiThread {
            (ShadowDialog.getLatestDialog() as ComponentDialog)
                .onBackPressedDispatcher
                .onBackPressed()
        }
        compose.waitForIdle()
        compose.onNodeWithText("Subtitles").assertDoesNotExist()
        assertFalse("back closes only the settings", compose.activity.isFinishing)
    }

    @Test
    fun `the offered episode takes the remote`() {
        runBlocking { preferences.update { it.copy(autoPlayNext = false) } }
        play()
        hideControls()

        player.finish()
        compose.waitForIdle()
        compose.onNode(hasContentDescription("Play ", substring = true) and hasText("Play")).assertIsFocused()

        press(Key.DirectionCenter)
        assertEquals("file-2", player.played.last().fileId)
    }

    @Test
    fun `a failure takes the remote to trying again`() {
        play()
        hideControls()

        player.fail()
        compose.waitForIdle()
        compose.onNode(hasText("Try again")).assertIsFocused()

        press(Key.DirectionCenter)
        assertEquals(1, player.retries)
    }

    @Test
    fun `a failure nothing here can mend takes the remote to the way out`() {
        play()
        hideControls()

        player.fail(offlineFailure().copy(retryable = false))
        compose.waitForIdle()

        control("Close the player").assertIsFocused()
        compose.onNode(hasText("Try again")).assertDoesNotExist()
    }

    @Test
    fun `over the bare picture the skip button takes the centre button, and the arrows still seek`() {
        val intro = PlaybackMarker(kind = MarkerKind.INTRO, startMs = 0, endMs = 60_000)
        play()
        player.load(listOf(Fixtures.part("file-1").copy(markers = listOf(intro))), DURATION_MS)
        hideControls()
        control("Close the player").assertDoesNotExist()
        compose.onNodeWithText("Skip intro").assertIsFocused()

        press(Key.DirectionCenter)
        assertEquals(listOf(60_000L), player.seeks)
        compose.onNodeWithText("Skip intro").assertDoesNotExist()

        player.reach(10_000)
        compose.waitForIdle()
        compose.onNodeWithText("Skip intro").assertIsFocused()
        press(Key.DirectionRight)
        assertEquals("an arrow is not the button's", 30_000L, player.seeks.last())
    }

    private companion object {
        const val DURATION_MS = 6_300_000L
    }
}
