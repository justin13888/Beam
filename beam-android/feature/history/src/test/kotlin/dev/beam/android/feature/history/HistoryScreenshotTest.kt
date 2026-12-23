package dev.beam.android.feature.history

import androidx.compose.ui.test.junit4.createComposeRule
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

/** Watch history, in every state, across the screenshot matrix (#532). */
@RunWith(ParameterizedRobolectricTestRunner::class)
class HistoryScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("history", case) { state ->
            HistoryScreen(state = historyIn(state), onOpenMedia = {}, onLoadMore = {}, onRetry = {})
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> = ScreenshotMatrix.cases(store = true)
    }
}

/** Watch history in [state], built from the shared fixtures. */
internal fun historyIn(state: ScreenState): HistoryUiState =
    when (state) {
        ScreenState.Loading -> {
            HistoryUiState(isLoading = true)
        }

        ScreenState.Empty -> {
            HistoryUiState()
        }

        ScreenState.Error -> {
            HistoryUiState(error = offlineFailure().message)
        }

        ScreenState.Content -> {
            HistoryUiState(
                entries =
                    listOf(
                        Fixtures.historyEntry(),
                        Fixtures
                            .historyEntry(
                                mediaId = "show-1",
                                completed = false,
                                media = Fixtures.show(),
                            ).copy(fileId = "file-2", positionSecs = 1_800.0, progressFraction = 0.2857),
                    ),
                total = 2uL,
            )
        }
    }
