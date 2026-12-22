package dev.beam.android.feature.explore

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Explore, rendered with a query, a filter and results, and put through the screen checks. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class ExploreScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `explore passes the accessibility checks`() {
        composeRule.setScreen { Explore() }

        composeRule.assertAccessible()
    }

    @Test
    fun `explore at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Explore() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/explore-font-scale-2.png")
    }

    @Composable
    private fun Explore() {
        ExploreScreen(
            state =
                ExploreUiState(
                    items =
                        listOf(
                            Fixtures.movie(),
                            Fixtures.show(),
                            Fixtures.movie(id = "movie-2", title = "Heat", year = 1995u),
                            Fixtures.movie(id = "movie-3", title = "Thief", year = 1981u),
                        ),
                    genres = listOf("Crime", "Drama", "Thriller"),
                    query = "samourai",
                    genre = "Crime",
                ),
            onQueryChange = {},
            onGenreChange = {},
            onMediaTypeChange = {},
            onSortChange = { _, _ -> },
            onClearFilters = {},
            onLoadMore = {},
            onRetry = {},
            onOpenMedia = {},
        )
    }
}
