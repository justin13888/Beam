package dev.beam.android.feature.explore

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
import uniffi.beam_client_core.MediaLanguages

/** Explore and search, in every state, across the screenshot matrix (#532). */
@RunWith(ParameterizedRobolectricTestRunner::class)
class ExploreScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("explore", case) { state ->
            ExploreScreen(
                state = exploreIn(state),
                onQueryChange = {},
                onGenreChange = {},
                onMediaTypeChange = {},
                onAudioLanguageChange = {},
                onSubtitleLanguageChange = {},
                onSortChange = { _, _ -> },
                onClearFilters = {},
                onLoadMore = {},
                onRetry = {},
                onOpenMedia = {},
                links = CatalogLinks(onOpenCollections = {}, onOpenPeople = {}),
            )
        }
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> = ScreenshotMatrix.cases()
    }
}

/**
 * Explore in [state], built from the shared fixtures.
 *
 * Empty is a catalogue with nothing in it and no filter applied, so the
 * reference shows the empty state a new server gives rather than a search that
 * matched nothing.
 */
internal fun exploreIn(state: ScreenState): ExploreUiState =
    when (state) {
        ScreenState.Loading -> {
            ExploreUiState(isLoading = true)
        }

        ScreenState.Empty -> {
            ExploreUiState()
        }

        ScreenState.Error -> {
            ExploreUiState(error = offlineFailure().message)
        }

        ScreenState.Content -> {
            ExploreUiState(
                items =
                    listOf(
                        Fixtures.movie(),
                        Fixtures.show(),
                        Fixtures.movie(id = "movie-2", title = "Heat", year = 1995u),
                        Fixtures.movie(id = "movie-3", title = "Thief", year = 1981u),
                    ),
                genres = listOf("Crime", "Drama", "Thriller"),
                languages = MediaLanguages(audio = listOf("en", "fr"), subtitle = listOf("en")),
                query = "samourai",
                genre = "Crime",
            )
        }
    }
