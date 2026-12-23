package dev.beam.android.feature.detail

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureScreenRoboImage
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
 * A series' detail page, with every action offered and a season of episodes,
 * put through the screen checks; and the source picker over it. The page's
 * references are [DetailScreenshotTest]'s; the picker's is here.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class DetailScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `a title's page passes the accessibility checks`() {
        composeRule.setScreen { Detail() }

        composeRule.assertAccessible()
    }

    @Test
    fun `a title's page passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Detail() }

        composeRule.assertAccessible()
    }

    @Test
    fun `the source picker passes the accessibility checks`() {
        composeRule.setScreen { Detail(isPickingSource = true) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the source picker says why from resources, not from the core's English`() {
        composeRule.setScreen { Detail(isPickingSource = true) }

        composeRule.onNodeWithText("Highest quality this device can play").assertExists()
        composeRule.onNodeWithText("No VC1 decoder on this device").assertExists()
    }

    // The picker is a bottom sheet, a window of its own, so the reference is of
    // the whole screen rather than of the page's root alone.
    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the source picker at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Detail(isPickingSource = true) }

        composeRule.assertAccessible()
        captureScreenRoboImage("src/test/screenshots/detail-source-picker-font-scale-2.png")
    }

    @Composable
    private fun Detail(isPickingSource: Boolean = false) {
        DetailScreen(
            state = detailIn(ScreenState.Content, isPickingSource = isPickingSource),
            onPlay = {},
            onSelectSeason = {},
            onPickSource = {},
            onDismissPicker = {},
            onDownload = { _, _, _ -> },
            onMessageShown = {},
            onRetry = {},
        )
    }
}
