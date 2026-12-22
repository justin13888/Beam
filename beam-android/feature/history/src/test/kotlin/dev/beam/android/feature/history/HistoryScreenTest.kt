package dev.beam.android.feature.history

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

/** Watch history, rendered with finished and unfinished entries and put through the screen checks. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class HistoryScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `history passes the accessibility checks`() {
        composeRule.setScreen { History() }

        composeRule.assertAccessible()
    }

    @Test
    fun `history at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { History() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/history-font-scale-2.png")
    }

    @Composable
    private fun History() {
        HistoryScreen(
            state =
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
                ),
            onOpenMedia = {},
            onLoadMore = {},
            onRetry = {},
        )
    }
}
