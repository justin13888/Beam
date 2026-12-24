package dev.beam.android.feature.settings

import android.content.Context
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf

/** The versions Settings names. */
@RunWith(RobolectricTestRunner::class)
class AboutSectionTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `the app and the server each name their own version`() {
        composeRule.setScreen { LazyColumn { aboutItems(appVersion = "0.2.0-rc.2", serverVersion = "0.2.0-rc.1") } }

        composeRule.onNodeWithText("0.2.0-rc.2").assertIsDisplayed()
        composeRule.onNodeWithText("0.2.0-rc.1").assertIsDisplayed()
    }

    @Test
    fun `a server that has not answered is said not to have`() {
        composeRule.setScreen { LazyColumn { aboutItems(appVersion = "0.2.0-rc.2", serverVersion = null) } }

        composeRule.onNodeWithText("Unknown until the server answers").assertIsDisplayed()
    }

    @Test
    fun `the app's version is the installed package's, with its pre-release suffix`() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        shadowOf(context.packageManager).getInternalMutablePackageInfo(context.packageName).versionName = "0.2.0-rc.1"

        assertEquals("0.2.0-rc.1", context.installedVersion())
    }
}
