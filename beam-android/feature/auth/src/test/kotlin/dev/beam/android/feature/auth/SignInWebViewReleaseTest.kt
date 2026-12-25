package dev.beam.android.feature.auth

import android.view.View
import android.view.ViewGroup
import android.webkit.ClientCertRequest
import android.webkit.WebView
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import dev.beam.android.core.testing.FakeDeviceCertificates
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.Fixtures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowWebView
import java.security.Principal
import java.security.PrivateKey
import java.security.cert.X509Certificate

/** The sign-in browser goes when its screen does (#606). */
@RunWith(RobolectricTestRunner::class)
@Config(shadows = [ShadowCertificatePreferences::class])
class SignInWebViewReleaseTest {
    @get:Rule
    val composeRule = createAndroidComposeRule<ComponentActivity>()

    private var shown by mutableStateOf(true)

    @Test
    fun `leaving the screen ends the sign-in, then destroys the browser`() {
        val destroyedAtEnd = mutableListOf<Boolean>()
        lateinit var browser: WebView
        show { destroyedAtEnd += shadowOf(browser).wasDestroyCalled() }
        browser = browser()
        assertFalse(shadowOf(browser).wasDestroyCalled())

        leave()

        assertEquals("ended once, while the browser could still be spoken to", listOf(false), destroyedAtEnd)
        assertTrue(shadowOf(browser).wasDestroyCalled())
    }

    @Test
    fun `the page opens once the remembered certificates are forgotten`() {
        show()
        val browser = browser()
        assertNull(shadowOf(browser).lastLoadedUrl)

        ShadowCertificatePreferences.cleared()

        assertEquals(LOGIN, shadowOf(browser).lastLoadedUrl)
    }

    @Test
    fun `a browser already destroyed opens nothing`() {
        show()
        val browser = browser()
        leave()

        ShadowCertificatePreferences.cleared()

        assertNull(shadowOf(browser).lastLoadedUrl)
    }

    @Test
    fun `cancelling the sign-in withdraws the question its browser left open`() {
        val servers = FakeServerRepository(stored = listOf(Fixtures.server(id = "home")))
        val signIn = AuthViewModel(servers, { true }, FakeDownloadRepository())
        val certificates = SignInCertificates(FakeDeviceCertificates())
        composeRule.setContent {
            AuthRoute(
                onSignedIn = {},
                onTryDemo = {},
                viewModel = signIn,
                certificates = certificates,
            )
        }
        signIn.connect("home")
        composeRule.waitForIdle()
        browser()
        certificates.answer(CertificateRequest())
        assertEquals("login.test", certificates.question.value?.host)

        signIn.onSignInCancelled()
        composeRule.waitForIdle()

        assertNull(certificates.question.value)
    }

    private fun show(onEnd: () -> Unit = {}) {
        composeRule.setContent {
            if (shown) SignInWebView(LOGIN, emptyList(), onSessionCookie = {}, onEnd = onEnd)
        }
        composeRule.waitForIdle()
    }

    private fun leave() {
        shown = false
        composeRule.waitForIdle()
    }

    private fun browser(): WebView =
        checkNotNull(find(composeRule.activity.window.decorView)) { "no browser on screen" }

    private fun find(view: View): WebView? =
        when (view) {
            is WebView -> view
            is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { find(view.getChildAt(it)) }
            else -> null
        }

    /** An identity provider asking the page for a certificate. */
    private class CertificateRequest : ClientCertRequest() {
        override fun getKeyTypes(): Array<String>? = null

        override fun getPrincipals(): Array<Principal>? = null

        override fun getHost(): String = "login.test"

        override fun getPort(): Int = 443

        override fun proceed(
            privateKey: PrivateKey?,
            chain: Array<out X509Certificate>?,
        ) = Unit

        override fun ignore() = Unit

        override fun cancel() = Unit
    }

    private companion object {
        const val LOGIN = "https://beam.test/v1/auth/login"
    }
}

/** Holds the answer to `clearClientCertPreferences`, which a real WebView gives later, until [cleared]. */
@Implements(WebView::class)
class ShadowCertificatePreferences : ShadowWebView() {
    companion object {
        private var waiting: Runnable? = null

        @Implementation
        @JvmStatic
        fun clearClientCertPreferences(onCleared: Runnable?) {
            waiting = onCleared
        }

        fun cleared() {
            checkNotNull(waiting) { "nothing was cleared" }.run()
        }
    }
}
