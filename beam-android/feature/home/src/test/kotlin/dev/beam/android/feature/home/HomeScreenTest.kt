package dev.beam.android.feature.home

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
 * Home, rendered from a populated state and put through the screen checks.
 * Its references are [HomeScreenshotTest]'s.
 */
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
    fun `home passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Home() }

        composeRule.assertAccessible()
    }

    @Composable
    private fun Home() {
        HomeScreen(
            state = homeStateIn(ScreenState.Content),
            onOpenMedia = {},
            onResume = {},
            onRetry = {},
        )
    }
}
