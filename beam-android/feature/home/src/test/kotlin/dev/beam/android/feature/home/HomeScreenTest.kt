package dev.beam.android.feature.home

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.model.LoadState
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Home, rendered from a populated state and put through the screen checks. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class HomeScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `home passes the accessibility checks`() {
        composeRule.setScreen { Home() }

        composeRule.assertAccessible()
    }

    @Test
    fun `home at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Home() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/home-font-scale-2.png")
    }

    @Composable
    private fun Home() {
        HomeScreen(
            state =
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
                ),
            onOpenMedia = {},
            onResume = {},
            onRetry = {},
        )
    }
}
