package dev.beam.android.feature.settings

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.model.SkipChoice
import dev.beam.android.core.model.SkipPreferences
import dev.beam.android.core.model.UserPreferences
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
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

    @Test
    fun `each kind of skip goes round its own three choices`() {
        var skips by mutableStateOf(SkipPreferences())
        composeRule.setScreen {
            Settings(populated.copy(preferences = UserPreferences(skips = skips)), onSkips = { skips = it })
        }

        composeRule.onNodeWithText("Intros").performClick()
        assertEquals(SkipPreferences(intro = SkipChoice.Automatic), skips)
        composeRule.onNodeWithText("Skip automatically").assertExists()

        composeRule.onNodeWithText("Intros").performClick()
        composeRule.onNodeWithText("Credits").performClick()
        assertEquals(SkipPreferences(intro = SkipChoice.Nothing, credits = SkipChoice.Automatic), skips)

        composeRule.onNodeWithText("Intros").performClick()
        assertEquals("round to the start", SkipPreferences(credits = SkipChoice.Automatic), skips)
    }

    @Composable
    private fun Settings(
        state: SettingsUiState = populated,
        onSkips: (SkipPreferences) -> Unit = {},
    ) {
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
            onSkips = onSkips,
        )
    }

    private val populated = settingsIn(ScreenState.Content)

    private val withError = populated.copy(error = "Could not sign out.".verbatim())
}
