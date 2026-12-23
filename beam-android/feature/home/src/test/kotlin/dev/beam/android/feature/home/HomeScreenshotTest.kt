package dev.beam.android.feature.home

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

/** Home, in every state, across the screenshot matrix (#532). */
@RunWith(ParameterizedRobolectricTestRunner::class)
class HomeScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("home", case) { state ->
            HomeScreen(state = homeStateIn(state), onOpenMedia = {}, onResume = {}, onRetry = {})
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> = ScreenshotMatrix.cases(store = true)
    }
}

/** Home in [state], built from the shared fixtures. */
internal fun homeStateIn(state: ScreenState): LoadState<HomeUiState> =
    when (state) {
        ScreenState.Loading -> {
            LoadState.Loading()
        }

        ScreenState.Empty -> {
            LoadState.Success(HomeUiState())
        }

        ScreenState.Error -> {
            val failure = offlineFailure()
            LoadState.Failure(failure.message, failure.retryable)
        }

        ScreenState.Content -> {
            LoadState.Success(
                HomeUiState(
                    continueWatching =
                        listOf(
                            Fixtures.continueWatching(),
                            Fixtures.continueWatching(
                                mediaId = "show-1",
                                fileId = "file-2",
                                media = Fixtures.show(),
                                episode = Fixtures.episode(),
                            ),
                        ),
                    recentlyAdded =
                        listOf(
                            Fixtures.movie(),
                            Fixtures.show(),
                            Fixtures.movie(id = "movie-2", title = "Heat"),
                        ),
                    topRated = listOf(Fixtures.show(id = "show-2", title = "Dark")),
                ),
            )
        }
    }
