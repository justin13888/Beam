package dev.beam.android.feature.auth

import androidx.compose.runtime.Composable
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.github.takahirom.roborazzi.ExperimentalRoborazziApi
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import dev.beam.android.core.model.verbatim
import dev.beam.android.core.testing.LargestFontScale
import dev.beam.android.core.testing.assertAccessible
import dev.beam.android.core.testing.setScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import uniffi.beam_client_core.CertificateDetails

/**
 * Sign-in, in each of the states that draw their own screen -- the address
 * form, a device code waiting for approval, and an unrecognised certificate --
 * put through the screen checks.
 *
 * The browser sign-in is not among them: it is a WebView, whose content is the
 * identity provider's page and not this app's to check. Its frame is recorded
 * by [AuthScreenshotTest], as is the device code; the address form with an
 * error and the certificate prompt keep their references here.
 */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w400dp-h800dp-xhdpi")
class AuthScreenTest {
    @get:Rule
    val composeRule = createComposeRule()

    @Test
    fun `the address form passes the accessibility checks`() {
        composeRule.setScreen { Auth(addressForm) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the address form at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Auth(addressForm) }

        composeRule.assertAccessible()
        composeRule.onRoot().captureRoboImage("src/test/screenshots/auth-font-scale-2.png")
    }

    @Test
    fun `a device code waiting for approval passes the accessibility checks`() {
        composeRule.setScreen { Auth(devicePrompt) }

        composeRule.assertAccessible()
    }

    @Test
    fun `a device code waiting for approval passes the accessibility checks at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Auth(devicePrompt) }

        composeRule.assertAccessible()
    }

    @Test
    fun `the certificate prompt passes the accessibility checks`() {
        composeRule.setScreen { Auth(certificatePrompt) }

        composeRule.assertAccessible()
    }

    // The prompt is a dialog, a window of its own, so the reference is of the
    // whole screen rather than of the screen's root alone.
    @OptIn(ExperimentalRoborazziApi::class)
    @Test
    fun `the certificate prompt at the largest font scale`() {
        composeRule.setScreen(fontScale = LargestFontScale) { Auth(certificatePrompt) }

        composeRule.assertAccessible()
        captureScreenRoboImage("src/test/screenshots/auth-certificate-prompt-font-scale-2.png")
    }

    @Test
    @Config(qualifiers = "w640dp-h240dp-land-xhdpi")
    fun `the demo can be opened from a short window at the largest font scale`() {
        var opened = 0
        composeRule.setScreen(fontScale = LargestFontScale) { Auth(AuthUiState(), onTryDemo = { opened++ }) }

        composeRule.onNodeWithText("Try the demo").performScrollTo().performClick()

        assertEquals(1, opened)
    }

    @Test
    fun `the demo waits for a connection under way`() {
        composeRule.setScreen { Auth(knownServersForm.copy(isConnecting = true)) }

        composeRule.onNodeWithText("Try the demo").assertIsNotEnabled()
    }

    @Composable
    private fun Auth(
        state: AuthUiState,
        onTryDemo: () -> Unit = {},
    ) {
        AuthScreen(
            state = state,
            onAddressChange = {},
            onConnect = {},
            onConnectExisting = {},
            onForget = {},
            onAcceptCertificate = {},
            onDeclineCertificate = {},
            onSessionCookie = {},
            onSignInCancelled = {},
            onSignedIn = {},
            onTryDemo = onTryDemo,
        )
    }

    private val addressForm = knownServersForm.copy(error = "Could not reach the server.".verbatim())

    private val certificatePrompt =
        addressForm.copy(
            pendingTrust =
                PendingTrust(
                    serverId = "https://beam.local:8000",
                    host = "beam.local",
                    details =
                        CertificateDetails(
                            sha256Fingerprint = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89",
                            spkiSha256Base64 = "c3BraQ==",
                            subject = "CN=beam.local",
                            issuer = "CN=beam.local",
                            notBeforeUnix = 0L,
                            notAfterUnix = 1_893_456_000L,
                            subjectAltNames = listOf("beam.local"),
                            serialHex = "01",
                            isSelfSigned = true,
                            isExpired = false,
                        ),
                ),
        )
}
