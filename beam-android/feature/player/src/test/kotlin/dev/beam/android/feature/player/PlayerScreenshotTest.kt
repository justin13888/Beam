package dev.beam.android.feature.player

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.player.TrackOption
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.offlineFailure
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner

/**
 * The player's controls, in every state they have, across the screenshot
 * matrix (#532).
 *
 * Loading, error and content: buffering, a playback that failed, and playing.
 * There is no empty player. As in [PlayerScreenTest], the controls are drawn
 * over black, which is what is behind them before the first frame.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
class PlayerScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("player", case) { state ->
            Box(modifier = Modifier.fillMaxSize().background(Color.Black)) {
                PlayerControls(
                    state = playerIn(state),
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
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> =
            ScreenshotMatrix.cases(setOf(ScreenState.Loading, ScreenState.Error, ScreenState.Content), store = true)
    }
}

/**
 * The player in [state]: the first part of two, with audio and subtitle
 * tracks to choose from, playing, buffering, or stopped by a failure.
 */
internal fun playerIn(state: ScreenState): PlayerScreenState {
    val playing =
        PlayerScreenState(
            playback =
                PlaybackUiState(
                    isPlaying = true,
                    positionMs = 1_234_000L,
                    durationMs = 6_300_000L,
                    partIndex = 0,
                    partCount = 2,
                    audioTracks =
                        listOf(
                            TrackOption(id = "a1", label = "English 5.1", isSelected = true),
                            TrackOption(id = "a2", label = "French stereo"),
                        ),
                    subtitleTracks =
                        listOf(
                            TrackOption(id = "s1", label = "English"),
                            TrackOption(id = "s2", label = "English (SDH)"),
                        ),
                ),
        )
    return when (state) {
        ScreenState.Content -> {
            playing
        }

        ScreenState.Loading -> {
            playing.copy(playback = playing.playback.copy(isPlaying = false, isBuffering = true))
        }

        // As the player reports a plan it could not fetch: the core's failure,
        // carried over unchanged.
        ScreenState.Error -> {
            val failure = offlineFailure()
            playing.copy(
                playback =
                    playing.playback.copy(
                        isPlaying = false,
                        error = PlaybackFailure(message = failure.message, isRetryable = failure.retryable),
                    ),
            )
        }

        ScreenState.Empty -> {
            error("the player has no $state state")
        }
    }
}
