package dev.beam.android.feature.downloads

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
 * Downloads, with a row in each section and so each row action, put through
 * the screen checks. Its references are [DownloadsScreenshotTest]'s.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class DownloadsScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `downloads pass the accessibility checks`() {
        composeRule.setScreen { Downloads() }

        composeRule.assertAccessible()
    }

    @Test
    fun `downloads pass the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Downloads() }

        composeRule.assertAccessible()
    }

    @Composable
    private fun Downloads() {
        DownloadsScreen(
            state = downloadsIn(ScreenState.Content),
            onPlay = {},
            onPause = {},
            onResume = {},
            onRemove = {},
        )
    }
}
