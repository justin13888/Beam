package dev.beam.android.feature.libraries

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

/** The libraries list, rendered from a populated state and put through the screen checks. */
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
    fun `libraries at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Libraries() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/libraries-font-scale-2.png")
    }

    @Composable
    private fun Libraries() {
        LibrariesScreen(
            state =
                LoadState.Success(
                    listOf(
                        Fixtures.library(),
                        Fixtures.library(id = "library-2", name = "Series", size = 0u),
                        Fixtures.library(id = "library-3", name = "Documentaries", scanRunning = true),
                    ),
                ),
            onOpenLibrary = {},
            onRetry = {},
        )
    }
}
