package dev.beam.android.feature.auth

import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.testing.PermissionPrompts
import dev.beam.android.core.testing.ProvidePermissionPrompts
import dev.beam.android.core.ui.ACCESS_LOCAL_NETWORK
import dev.beam.android.core.ui.LOCAL_NETWORK_PERMISSION_API
import dev.beam.android.core.ui.rememberLocalNetworkAccess
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

/**
 * Every way sign-in connects asks for the local network permission first on
 * Android 17, and connects whatever the answer (#552). Adding a server from
 * settings opens this same screen, so it is covered here too.
 *
 * Robolectric runs API 37, the level that first asks; the level below it is
 * named to the request rather than run.
 */
@RunWith(RobolectricTestRunner::class)
class AuthLocalNetworkTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val prompts = PermissionPrompts(allow = false)
    private val connected = mutableListOf<String?>()

    private fun string(id: Int): String =
        ApplicationProvider.getApplicationContext<android.content.Context>().getString(id)

    private fun showForm(sdkInt: Int = LOCAL_NETWORK_PERMISSION_API) {
        composeRule.setContent {
            ProvidePermissionPrompts(prompts) {
                AuthScreen(
                    state = knownServersForm,
                    onAddressChange = {},
                    onConnect = { connected += null },
                    onConnectExisting = { connected += it },
                    onForget = {},
                    onAcceptCertificate = {},
                    onDeclineCertificate = {},
                    onSessionCookie = {},
                    onSignInCancelled = {},
                    onSignedIn = {},
                    localNetwork = rememberLocalNetworkAccess(sdkInt),
                )
            }
        }
    }

    @Test
    fun `connecting to a typed address asks first, and connects though refused`() {
        showForm()

        composeRule.onNode(hasText(string(R.string.auth_connect)) and hasClickAction()).performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(listOf<String?>(null), connected)
    }

    @Test
    fun `connecting from the keyboard asks first`() {
        showForm()

        composeRule.onNode(hasSetTextAction()).performImeAction()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(listOf<String?>(null), connected)
    }

    @Test
    fun `connecting to a known server asks first, and connects to that server`() {
        showForm()

        composeRule.onNode(hasText("Cabin") and hasClickAction()).performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(listOf<String?>("https://cabin.local:8000"), connected)
    }

    @Test
    fun `below Android 17 connecting asks nothing`() {
        showForm(sdkInt = LOCAL_NETWORK_PERMISSION_API - 1)

        composeRule.onNode(hasText(string(R.string.auth_connect)) and hasClickAction()).performClick()

        assertEquals(emptyList<String>(), prompts.asked)
        assertEquals(listOf<String?>(null), connected)
    }
}
