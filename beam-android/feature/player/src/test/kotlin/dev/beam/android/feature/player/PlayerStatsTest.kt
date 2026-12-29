package dev.beam.android.feature.player

import android.content.ClipboardManager
import android.content.Context
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.assertAccessible
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.RuntimeEnvironment

/** The stats, on a television: there with the controls the remote has to reach them. */
class PlayerStatsTest : TelevisionPlayerTest() {
    private val resources = RuntimeEnvironment.getApplication().resources

    @Test
    fun `they open from the settings, follow the film, and close`() {
        player.measured = MEASURED
        play()
        compose.onNodeWithText("Dropped frames").assertDoesNotExist()

        open()
        compose.onNodeWithText("3 of 2400", substring = true).assertExists()
        compose.onNodeWithText("Subtitles").assertDoesNotExist()
        compose.assertAccessible()

        player.measured = MEASURED.copy(droppedFrames = 9)
        compose.mainClock.advanceTimeBy(1_100)
        compose.onNodeWithText("9 of 2400", substring = true).assertExists()

        compose.onNodeWithText("Close stats").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Dropped frames").assertDoesNotExist()
    }

    @Test
    fun `over the bare picture they stay, and leave the remote to the film`() {
        player.measured = MEASURED
        play()
        open()
        hideControls()

        compose.onNodeWithText("Dropped frames").assertExists()
        compose.onNodeWithText("Copy stats").assertDoesNotExist()
        press(Key.DirectionRight)
        assertEquals(listOf(30_000L), player.seeks)
    }

    @Test
    fun `the remote reaches the copy, which names neither the title nor the server`() {
        player.measured = MEASURED
        play()
        open()
        control("Close the player").performSemanticsAction(SemanticsActions.RequestFocus)
        press(Key.DirectionDown)
        compose.onNode(hasText("Copy stats")).assertIsFocused()

        press(Key.DirectionCenter)

        val clipboard =
            RuntimeEnvironment.getApplication().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val copied =
            clipboard.primaryClip!!
                .getItemAt(0)
                .text
                .toString()
        assertTrue(copied, "Dropped frames: 3 of 2400" in copied)
        for (secret in listOf(request().title, "file-1", "media-1", "episode-1", "beam.test")) {
            assertFalse("$secret in $copied", secret in copied)
        }
    }

    @Test
    fun `a row says what the file and this device make of it`() {
        val rows = rows(PlayerScreenState(playback = playing(), sources = listOf(Fixtures.source())), MEASURED)

        assertEquals("mkv", rows["Container"])
        assertEquals("hevc · 3840x2160 · 23.976 fps", rows["Video"])
        assertEquals("eac3 · 6 ch · 48000 Hz", rows["Audio"])
        assertEquals("c2.qti.hevc.decoder", rows["Video decoder"])
        assertEquals("24.0 Mbps", rows["Average bit rate"])
        assertEquals("1920x1080", rows["Drawn in"])
        assertEquals("28.4 s", rows["Buffer"])
        assertEquals("45.2 Mbps", rows["Connection"])
        assertEquals("2 (3.4 s)", rows["Stalls"])
        assertEquals("1.0x", rows["Speed"])
        assertEquals("1:40", rows["Playback position"])
    }

    @Test
    fun `while a television plays, only what is known of the file is said, and not which television`() {
        val rows = rows(PlayerScreenState(playback = playing().copy(castingTo = "Living Room")), stats = null)

        assertEquals(setOf("Delivery", "Speed", "Playback position"), rows.keys)
        assertFalse(rows.values.any { "Living Room" in it })
    }

    private fun open() {
        control("Playback settings").performClick()
        compose.waitForIdle()
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Stats for nerds"))
        compose.onNodeWithText("Stats for nerds").performClick()
        compose.waitForIdle()
    }

    private fun rows(
        state: PlayerScreenState,
        stats: PlaybackStats?,
    ) = statRows(state, stats, resources).associate { resources.getString(it.label) to it.value }

    private fun playing() =
        PlaybackUiState(
            request = request(),
            positionMs = 100_000L,
        )

    private companion object {
        val MEASURED =
            PlaybackStats(
                video = PlaybackStats.VideoStream("hevc", 3840, 2160, 23.976f),
                audio = PlaybackStats.AudioStream("eac3", 6, 48_000),
                videoDecoder = "c2.qti.hevc.decoder",
                droppedFrames = 3,
                totalFrames = 2_400,
                surfaceWidth = 1920,
                surfaceHeight = 1080,
                bufferedMs = 28_400L,
                connectionBitsPerSecond = 45_200_000L,
                stallCount = 2,
                stalledMs = 3_400L,
            )
    }
}
