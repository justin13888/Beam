package dev.beam.android.feature.settings

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.model.verbatim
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
 * Settings with every section shown -- an administrator, two servers, signed-in
 * devices, trusted certificates, language preferences -- put through the
 * screen checks.
 *
 * Rendered on a tall screen so the whole list is composed and checked, not
 * just the part a phone shows before scrolling. That is also why its two
 * references stay here rather than in [SettingsScreenshotTest]: they are the
 * only ones of the whole list.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h2400dp-xhdpi")
class SettingsScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `settings pass the accessibility checks`() {
        composeRule.setScreen { Settings() }

        composeRule.assertAccessible()
    }

    @Test
    fun `settings at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Settings() }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/settings-font-scale-2.png")
    }

    @Test
    fun `the error dialog passes the accessibility checks`() {
        composeRule.setScreen { Settings(withError) }

        composeRule.assertAccessible()
    }

    // The dialog is a window of its own, so the reference is of the whole
    // screen rather than of the screen's root alone.
    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the error dialog at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Settings(withError) }

        composeRule.assertAccessible()
        captureScreenRoboImage("src/test/screenshots/settings-error-font-scale-2.png")
    }

    @Composable
    private fun Settings(state: SettingsUiState = populated) {
        SettingsScreen(
            state = state,
            appVersion = "1.2.3",
            onOpenHistory = {},
            onOpenAdmin = {},
            onThemeMode = {},
            onPaletteSource = {},
            onQuality = {},
            onAutoPlayNext = {},
            onAllowSoftwareDecode = {},
            onDownloadOverCellular = {},
            onRevokeSession = {},
            onForgetCertificates = {},
            onSignOut = {},
            onSignOutEverywhere = {},
        )
    }

    private val populated = settingsIn(ScreenState.Content)

    private val withError = populated.copy(error = "Could not sign out.".verbatim())
}
