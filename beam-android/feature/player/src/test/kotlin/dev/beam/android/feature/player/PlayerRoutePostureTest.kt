// Cast is @UnstableApi, like the button it readies.
@file:UnstableApi

package dev.beam.android.feature.player

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.unit.dp
import androidx.media3.cast.Cast
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.window.layout.FoldingFeature.Orientation
import androidx.window.layout.FoldingFeature.State
import androidx.window.testing.layout.FoldingFeature
import androidx.window.testing.layout.TestWindowLayoutInfo
import androidx.window.testing.layout.WindowLayoutInfoPublisherRule
import dev.beam.android.core.media.session.PlayerProvider
import dev.beam.android.core.testing.setScreen
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/**
 * The route re-lays itself out when the window folds mid-film (#533).
 *
 * [PlayerPostureTest] covers the layout for a given posture; this drives the
 * posture through the window itself -- the fold the platform publishes, read
 * by `currentWindowAdaptiveInfo` in [PlayerRoute] -- while the route is shown,
 * and checks the film is not restarted by it.
 *
 * At mdpi, where a pixel is a dp, so the fold's pixel bounds read as dp.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w700dp-h840dp-mdpi")
class PlayerRoutePostureTest {
    // Outermost, so the publisher is in place before the activity reads its
    // window's layout.
    @get:Rule(order = 0)
    val windowLayout = WindowLayoutInfoPublisherRule()

    @get:Rule(order = 1)
    val composeRule = createAndroidComposeRule<ComponentActivity>()

    // The route composes the video surface, which asks for the decoder. A real
    // one: Robolectric hosts an ExoPlayer, it just never decodes.
    private val exoPlayer: ExoPlayer = ExoPlayer.Builder(RuntimeEnvironment.getApplication()).build()

    // The app's player does this as it is made, before this screen draws the
    // button that chooses a television.
    @Before
    fun setUp() = Cast.getSingletonInstance(RuntimeEnvironment.getApplication()).initialize()

    @After
    fun tearDown() = exoPlayer.release()

    @Test
    fun `folding half-open mid-film moves the controls below the fold without restarting`() {
        val player = FakeBeamPlayer()
        val model =
            viewModel(
                player = player,
                playerProvider =
                    object : PlayerProvider {
                        override fun exoPlayer(): ExoPlayer = exoPlayer
                    },
            )
        composeRule.setScreen { PlayerRoute(request = request(), onClose = {}, viewModel = model) }
        composeRule.waitForIdle()
        // Paused, so the controls do not fade out on their own while flat and
        // there is a close button to measure in every posture.
        model.togglePlayPause()
        composeRule.waitForIdle()

        assertTrue("flat, the controls are over the picture", closeTop() < FOLD_TOP.dp)

        // A fold across the middle of the window, half-open: the tabletop posture.
        val fold =
            FoldingFeature(
                activity = composeRule.activity,
                size = FOLD_BOTTOM - FOLD_TOP,
                state = State.HALF_OPENED,
                orientation = Orientation.HORIZONTAL,
            )
        windowLayout.overrideWindowLayoutInfo(TestWindowLayoutInfo(listOf(fold)))
        composeRule.waitForIdle()

        assertTrue("tabletop, the close button is below the fold", closeTop() >= FOLD_BOTTOM.dp)

        // Opened flat again, the controls go back over the picture.
        windowLayout.overrideWindowLayoutInfo(TestWindowLayoutInfo(emptyList()))
        composeRule.waitForIdle()

        assertTrue("flat again, the controls are over the picture", closeTop() < FOLD_TOP.dp)
        // Re-laid out, not restarted: the film was asked for once.
        assertEquals(listOf(request()), player.played)
    }

    private fun closeTop() = composeRule.onNodeWithContentDescription("Close the player").getBoundsInRoot().top

    private companion object {
        // The fold [FoldingFeature] centres in the 840-pixel-high window.
        const val FOLD_TOP = 410
        const val FOLD_BOTTOM = 430
    }
}
