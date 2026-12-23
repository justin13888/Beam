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
import org.junit.rules.TestRule
import org.junit.runner.Description
import org.junit.runner.RunWith
import org.junit.runners.model.Statement
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.annotation.Config
import java.util.TimeZone

/**
 * Every page of the admin area, populated, put through the screen checks at
 * the default and the largest font scale.
 *
 * Rendered on a tall screen so the dashboard's whole list is composed and
 * checked, not just the part a phone shows before scrolling. That is also why
 * its references stay here beside [AdminScreenshotTest]'s: they are the only
 * ones of each whole page.
 *
 * The time zone is pinned to UTC, as `ScreenVariantRule` pins it for the
 * matrix: the logs, events and library-telemetry pages show instants in the
 * device's zone, so without it the references verify only on a host whose
 * zone they were recorded in (#556). That rule cannot be used here because it
 * also sets the window qualifiers, which would replace the tall window above.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h2400dp-xhdpi")
class AdminScreensTest(
    private val page: AdminPageFixture,
) {
    @get:Rule(order = 0)
    val utc: TestRule = UtcTimeZoneRule()

    @get:Rule(order = 1)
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

/** Runs a test with the default time zone set to UTC, restoring it after. */
private class UtcTimeZoneRule : TestRule {
    override fun apply(
        base: Statement,
        description: Description,
    ): Statement =
        object : Statement() {
            override fun evaluate() {
                val zone = TimeZone.getDefault()
                TimeZone.setDefault(TimeZone.getTimeZone("UTC"))
                try {
                    base.evaluate()
                } finally {
                    TimeZone.setDefault(zone)
                }
            }
        }
}
