package dev.beam.android.feature.detail

import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.Fixtures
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
import uniffi.beam_client_core.Playability
import uniffi.beam_client_core.RejectedSource
import uniffi.beam_client_core.RejectionCause
import uniffi.beam_client_core.RejectionReason
import uniffi.beam_client_core.SelectionReason
import uniffi.beam_client_core.SourceSelection

/**
 * A title's page, in every state it has, across the screenshot matrix (#532).
 *
 * Loading, error and content: a title is opened from somewhere it was listed,
 * so it exists or the request fails -- there is no empty page between them.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
class DetailScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("detail", case) { state ->
            DetailScreen(
                state = detailIn(state),
                onPlay = {},
                onSelectSeason = {},
                onPickSource = {},
                onDismissPicker = {},
                onDownload = { _, _, _ -> },
                onMessageShown = {},
                onRetry = {},
            )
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
 * A series' page in [state]: every action offered and a season of episodes,
 * one watched and one with no file; with [isPickingSource], the source picker
 * open over it.
 */
internal fun detailIn(
    state: ScreenState,
    isPickingSource: Boolean = false,
): LoadState<DetailUiState> =
    when (state) {
        ScreenState.Loading -> {
            LoadState.Loading()
        }

        ScreenState.Error -> {
            val failure = offlineFailure()
            LoadState.Failure(failure.message, failure.retryable)
        }

        ScreenState.Content -> {
            LoadState.Success(seriesPage(isPickingSource))
        }

        ScreenState.Empty -> {
            error("detail has no $state state")
        }
    }

private fun seriesPage(isPickingSource: Boolean): DetailUiState {
    val uhd = Fixtures.source(fileId = "uhd")
    val hd = Fixtures.source(fileId = "hd", width = 1920u, height = 1080u, videoCodec = "h264")
    val vc1 = Fixtures.source(fileId = "vc1", width = 1920u, height = 1080u, videoCodec = "vc1")
    return DetailUiState(
        detail =
            Fixtures.showDetail(
                seasons =
                    listOf(
                        Fixtures.season(
                            number = 1u,
                            episodes =
                                listOf(
                                    Fixtures.episode(played = true),
                                    Fixtures.episode(id = "episode-2", number = 2u, title = "Return"),
                                    Fixtures.episode(id = "episode-3", number = 3u, fileId = null),
                                ),
                        ),
                        Fixtures.season(number = 2u),
                    ),
            ),
        selectedSeason = 1u,
        sources = listOf(uhd, hd, vc1),
        selection =
            SourceSelection(
                source = uhd,
                playability = Playability.Hardware,
                audioTrackIndex = null,
                reason = SelectionReason.Highest,
                // The row reads the cause from resources; the core's English
                // detail is never shown.
                rejected =
                    listOf(
                        RejectedSource(
                            fileId = vc1.fileId,
                            reason = RejectionReason.VIDEO_CODEC_UNSUPPORTED,
                            cause = RejectionCause.VideoCodecUnsupported(codec = "VC1"),
                            detail = "",
                        ),
                    ),
            ),
        isPickingSource = isPickingSource,
    )
}
