package dev.beam.android.core.ui

import androidx.activity.compose.LocalActivityResultRegistryOwner
import androidx.activity.result.ActivityResultRegistry
import androidx.activity.result.ActivityResultRegistryOwner
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.foundation.text.BasicText
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.core.app.ActivityOptionsCompat
import dev.beam.android.core.testing.PermissionPrompts
import dev.beam.android.core.testing.ProvidePermissionPrompts
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows

/**
 * Asking for the local network permission before connecting (#552).
 *
 * Robolectric runs API 37 (gradle/robolectric/robolectric.properties), the
 * level that first asks. The level below it is only named to the request, not
 * run; the permission check is the real one either way, and [PermissionPrompts]
 * answers in place of the system's prompt.
 */
@RunWith(RobolectricTestRunner::class)
class LocalNetworkPermissionTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val prompts = PermissionPrompts()
    private var connections = 0

    private fun connectButton(sdkInt: Int) {
        composeRule.setContent {
            ProvidePermissionPrompts(prompts) {
                val access = rememberLocalNetworkAccess(sdkInt)
                Button(onClick = { access.beforeConnecting { connections++ } }) { Text("Connect") }
            }
        }
    }

    @Test
    fun `on API 37 connecting asks first and connects once allowed`() {
        connectButton(sdkInt = LOCAL_NETWORK_PERMISSION_API)

        composeRule.onNodeWithText("Connect").performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(1, connections)
    }

    @Test
    fun `on API 37 a refusal still connects, for a server on a public address`() {
        prompts.allow = false
        connectButton(sdkInt = LOCAL_NETWORK_PERMISSION_API)

        composeRule.onNodeWithText("Connect").performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(1, connections)
    }

    @Test
    fun `a refusal asks again on the next connection`() {
        prompts.allow = false
        connectButton(sdkInt = LOCAL_NETWORK_PERMISSION_API)

        composeRule.onNodeWithText("Connect").performClick()
        composeRule.onNodeWithText("Connect").performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK, ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(2, connections)
    }

    @Test
    fun `once granted nothing is asked again`() {
        connectButton(sdkInt = LOCAL_NETWORK_PERMISSION_API)

        composeRule.onNodeWithText("Connect").performClick()
        composeRule.onNodeWithText("Connect").performClick()

        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        assertEquals(2, connections)
    }

    @Test
    fun `below API 37 nothing is asked`() {
        connectButton(sdkInt = LOCAL_NETWORK_PERMISSION_API - 1)

        composeRule.onNodeWithText("Connect").performClick()

        assertEquals(emptyList<String>(), prompts.asked)
        assertEquals(1, connections)
    }

    @Test
    fun `opening signed in without the permission asks before showing the app`() {
        prompts.allow = false
        var ready by mutableStateOf(false)
        composeRule.setContent {
            ProvidePermissionPrompts(prompts) {
                LocalNetworkLaunchGate(isReady = ready, isSignedIn = true, sdkInt = LOCAL_NETWORK_PERMISSION_API) {
                    BasicText("Home")
                }
            }
        }
        // Not yet asked: whether there is a session is not known until the
        // stored one has been read.
        assertEquals(emptyList<String>(), prompts.asked)

        ready = true
        composeRule.waitForIdle()

        // Asked once, and the app shown whatever the answer.
        assertEquals(listOf(ACCESS_LOCAL_NETWORK), prompts.asked)
        composeRule.onNodeWithText("Home").assertExists()
    }

    @Test
    fun `the app waits for the answer at launch`() {
        // A registry that never answers is a prompt still on screen.
        val unanswered =
            object : ActivityResultRegistry() {
                var asked = 0

                override fun <I, O> onLaunch(
                    requestCode: Int,
                    contract: ActivityResultContract<I, O>,
                    input: I,
                    options: ActivityOptionsCompat?,
                ) {
                    asked++
                }
            }
        composeRule.setContent {
            CompositionLocalProvider(
                LocalActivityResultRegistryOwner provides
                    object : ActivityResultRegistryOwner {
                        override val activityResultRegistry = unanswered
                    },
            ) {
                LocalNetworkLaunchGate(isReady = true, isSignedIn = true, sdkInt = LOCAL_NETWORK_PERMISSION_API) {
                    BasicText("Home")
                }
            }
        }
        composeRule.waitForIdle()

        assertEquals(1, unanswered.asked)
        composeRule.onNodeWithText("Home").assertDoesNotExist()
    }

    @Test
    fun `opening signed in with the permission held asks nothing`() {
        Shadows.shadowOf(RuntimeEnvironment.getApplication()).grantPermissions(ACCESS_LOCAL_NETWORK)
        launchGate(isSignedIn = true, sdkInt = LOCAL_NETWORK_PERMISSION_API)

        assertEquals(emptyList<String>(), prompts.asked)
        composeRule.onNodeWithText("Home").assertExists()
    }

    @Test
    fun `opening signed out asks nothing, since sign-in asks for itself`() {
        launchGate(isSignedIn = false, sdkInt = LOCAL_NETWORK_PERMISSION_API)

        assertEquals(emptyList<String>(), prompts.asked)
        composeRule.onNodeWithText("Home").assertExists()
    }

    @Test
    fun `opening signed in below API 37 asks nothing`() {
        launchGate(isSignedIn = true, sdkInt = LOCAL_NETWORK_PERMISSION_API - 1)

        assertEquals(emptyList<String>(), prompts.asked)
        composeRule.onNodeWithText("Home").assertExists()
    }

    @Test
    fun `signing in after opening is not asked about again at the gate`() {
        prompts.allow = false
        var signedIn by mutableStateOf(false)
        composeRule.setContent {
            ProvidePermissionPrompts(prompts) {
                LocalNetworkLaunchGate(isReady = true, isSignedIn = signedIn, sdkInt = LOCAL_NETWORK_PERMISSION_API) {
                    BasicText("Home")
                }
            }
        }
        composeRule.waitForIdle()

        signedIn = true
        composeRule.waitForIdle()

        assertEquals(emptyList<String>(), prompts.asked)
        composeRule.onNodeWithText("Home").assertExists()
    }

    private fun launchGate(
        isSignedIn: Boolean,
        sdkInt: Int,
    ) {
        composeRule.setContent {
            ProvidePermissionPrompts(prompts) {
                LocalNetworkLaunchGate(isReady = true, isSignedIn = isSignedIn, sdkInt = sdkInt) {
                    BasicText("Home")
                }
            }
        }
        composeRule.waitForIdle()
    }
}
