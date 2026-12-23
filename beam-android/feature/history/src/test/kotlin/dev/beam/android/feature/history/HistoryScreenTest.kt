package dev.beam.android.feature.history

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Watch history, rendered with finished and unfinished entries and put through
 * the screen checks. Its references are [HistoryScreenshotTest]'s.
 */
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
    fun `history passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { History() }

        composeRule.assertAccessible()
    }

    @Composable
    private fun History() {
        HistoryScreen(
            state = historyIn(ScreenState.Content),
            onOpenMedia = {},
            onLoadMore = {},
            onRetry = {},
        )
    }
}
