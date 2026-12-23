package dev.beam.android.feature.player

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.adaptive.HingeInfo
import androidx.compose.material3.adaptive.Posture
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * The player lays itself out around a fold (#533): the picture above it and
 * the controls below it when half-open in the tabletop posture, the controls
 * over the picture otherwise.
 *
 * At mdpi, where a pixel is a dp, so a fold reported in pixels is placed in
 * dp the assertions can read.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w700dp-h840dp-mdpi")
class PlayerPostureTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `only a tabletop posture with a fold across the screen splits the player`() {
        val across = hinge(Rect(0f, 420f, 700f, 440f), isVertical = false)
        val upright = hinge(Rect(340f, 0f, 360f, 840f), isVertical = true)

        // `posture to layout`.
        val cases =
            listOf(
                Posture() to PlayerPosture.Flat,
                // Half-open as a book: the fold runs top to bottom.
                Posture(isTabletop = false, hingeList = listOf(upright)) to PlayerPosture.Flat,
                Posture(isTabletop = true, hingeList = listOf(across)) to
                    PlayerPosture.Tabletop(foldTop = 420f, foldBottom = 440f),
                // The across fold is the one split at, whichever is listed first.
                Posture(isTabletop = true, hingeList = listOf(upright, across)) to
                    PlayerPosture.Tabletop(foldTop = 420f, foldBottom = 440f),
                // Tabletop with no fold to split at is laid out flat, not at zero.
                Posture(isTabletop = true, hingeList = emptyList()) to PlayerPosture.Flat,
            )

        for ((posture, expected) in cases) {
            assertEquals("$posture", expected, playerPostureOf(posture))
        }
    }

    @Test
    fun `in tabletop the picture is above the fold and the controls below it`() {
        composeRule.setScreen {
            Frame(PlayerPosture.Tabletop(foldTop = 420f, foldBottom = 440f), playerIn(hidden = true))
        }

        val video = composeRule.onNodeWithTag(VIDEO).getBoundsInRoot()
        assertEquals(0.dp, video.top)
        assertEquals(420.dp, video.bottom)

        // Shown although the state has hidden them: below the fold they cover
        // nothing, and hiding them would leave the half a blank black.
        val close = composeRule.onNodeWithContentDescription("Close the player").getBoundsInRoot()
        val controls = composeRule.onNodeWithTag(CONTROLS).getBoundsInRoot()
        assertTrue("close at ${close.top}, below the hinge", close.top >= 440.dp)
        assertEquals(440.dp, controls.top)
        assertEquals(840.dp, controls.bottom)
    }

    @Test
    fun `flat, the controls lie over the whole picture`() {
        composeRule.setScreen { Frame(PlayerPosture.Flat, playerIn(hidden = false)) }

        val video = composeRule.onNodeWithTag(VIDEO).getBoundsInRoot()
        val controls = composeRule.onNodeWithTag(CONTROLS).getBoundsInRoot()
        assertEquals(video, controls)
        assertEquals(840.dp, video.bottom)
    }

    @Test
    fun `flat, hidden controls stay hidden`() {
        composeRule.setScreen { Frame(PlayerPosture.Flat, playerIn(hidden = true)) }

        composeRule.onNodeWithContentDescription("Close the player").assertDoesNotExist()
    }

    @Composable
    private fun Frame(
        posture: PlayerPosture,
        state: PlayerScreenState,
    ) {
        PlayerFrame(
            posture = posture,
            modifier = Modifier.fillMaxSize(),
            video = { modifier -> Box(modifier.testTag(VIDEO)) },
        ) { modifier ->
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
                modifier = modifier.testTag(CONTROLS),
                posture = posture,
            )
        }
    }

    private fun playerIn(hidden: Boolean): PlayerScreenState =
        playerIn(ScreenState.Content).copy(areControlsVisible = !hidden)

    private fun hinge(
        bounds: Rect,
        isVertical: Boolean,
    ): HingeInfo =
        HingeInfo(bounds = bounds, isFlat = false, isVertical = isVertical, isSeparating = true, isOccluding = true)

    private companion object {
        const val VIDEO = "video"
        const val CONTROLS = "controls"
    }
}
