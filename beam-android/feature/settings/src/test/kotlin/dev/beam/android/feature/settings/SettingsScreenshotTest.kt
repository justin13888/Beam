package dev.beam.android.feature.settings

import androidx.compose.ui.test.junit4.createComposeRule
import dev.beam.android.core.testing.Fixtures
import dev.beam.android.core.testing.ScreenState
import dev.beam.android.core.testing.ScreenVariantRule
import dev.beam.android.core.testing.ScreenshotCase
import dev.beam.android.core.testing.ScreenshotMatrix
import dev.beam.android.core.testing.captureScreen
import dev.beam.android.core.testing.offlineFailure
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import uniffi.beam_client_core.LanguagePreferences
import uniffi.beam_client_core.SessionState
import uniffi.beam_client_core.SubtitleMode

/**
 * Settings, in every state it has, across the screenshot matrix (#532).
 *
 * Error and content only: the preferences are on the device and render at
 * once, so there is nothing to load and no list that can be empty. The error
 * is an action that failed -- signing out, revoking a session -- shown in a
 * dialog over the settings.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
class SettingsScreenshotTest(
    private val case: ScreenshotCase,
) {
    @get:Rule(order = 0)
    val variant = ScreenVariantRule(case.variant)

    @get:Rule(order = 1)
    val composeRule = createComposeRule()

    @Test
    fun screenshot() {
        composeRule.captureScreen("settings", case) { state ->
            SettingsScreen(
                state = settingsIn(state),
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
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}")
        fun cases(): List<ScreenshotCase> = ScreenshotMatrix.cases(setOf(ScreenState.Error, ScreenState.Content))
    }
}

/**
 * Settings in [state]: every section shown -- an administrator, two servers,
 * signed-in devices, trusted certificates, language preferences -- and, for
 * the error state, a failed action's dialog over them.
 */
internal fun settingsIn(state: ScreenState): SettingsUiState {
    val populated =
        SettingsUiState(
            server = Fixtures.server(),
            serverVersion = "1.2.3",
            user = Fixtures.user(),
            sessions =
                listOf(
                    Fixtures.deviceSession(isCurrent = true),
                    Fixtures.deviceSession(id = "session-2", ip = "10.0.0.7", name = "Firefox on Linux"),
                ),
            trustedCertificates = listOf("AB:CD:EF:01:23:45:67:89"),
            clientCertificate = "viewer@home",
            servers =
                listOf(
                    Fixtures.server(),
                    Fixtures.server(
                        id = "https://cabin.local:8000",
                        displayName = "Cabin",
                        isActive = false,
                        state = SessionState.LoggedOut,
                    ),
                ),
            languages = LanguagePreferences(listOf("eng", "fra"), listOf("eng"), SubtitleMode.FORCED_ONLY),
        )
    return when (state) {
        ScreenState.Content -> populated
        ScreenState.Error -> populated.copy(error = offlineFailure().message)
        ScreenState.Loading, ScreenState.Empty -> error("settings has no $state state")
    }
}
