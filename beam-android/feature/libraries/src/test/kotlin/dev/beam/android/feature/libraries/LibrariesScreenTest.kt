package dev.beam.android.feature.libraries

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
 * The libraries list, rendered from a populated state and put through the
 * screen checks. Its references are [LibrariesScreenshotTest]'s.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class LibrariesScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `libraries pass the accessibility checks`() {
        composeRule.setScreen { Libraries() }

        composeRule.assertAccessible()
    }

    @Test
    fun `libraries pass the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Libraries() }

        composeRule.assertAccessible()
    }

    @Composable
    private fun Libraries() {
        LibrariesScreen(state = librariesIn(ScreenState.Content), onOpenLibrary = {}, onRetry = {})
    }
}
