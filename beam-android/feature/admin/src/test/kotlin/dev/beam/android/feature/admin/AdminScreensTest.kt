package dev.beam.android.feature.admin

import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.captureRoboImage
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Every page of the admin area, populated, put through the screen checks at
 * the default and the largest font scale.
 *
 * Rendered on a tall screen so the dashboard's whole list is composed and
 * checked, not just the part a phone shows before scrolling. That is also why
 * its references stay here beside [AdminScreenshotTest]'s: they are the only
 * ones of each whole page.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h2400dp-xhdpi")
class AdminScreensTest(
    private val page: AdminPageFixture,
) {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `the page passes the accessibility checks`() {
        composeRule.setScreen { page.Content(ScreenState.Content) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the page at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { page.Content(ScreenState.Content) }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/admin-${page.slug}-font-scale-2.png")
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun pages(): List<Array<Any>> = AdminPageFixture.entries.map { arrayOf(it) }
    }
}
