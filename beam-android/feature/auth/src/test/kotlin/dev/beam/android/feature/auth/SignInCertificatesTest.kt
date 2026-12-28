package dev.beam.android.feature.auth

import android.os.Looper
import android.webkit.ClientCertRequest
import dev.beam.android.core.testing.FakeDeviceCertificates
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.security.KeyPairGenerator
import java.security.Principal
import java.security.PrivateKey
import java.security.cert.X509Certificate

/** Which certificate the sign-in browser shows to whom. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class SignInCertificatesTest {
    private val serverKey = key()
    private val providerKey = key()
    private val device =
        FakeDeviceCertificates().apply {
            install("viewer", serverKey, emptyList())
            install("work", providerKey, emptyList())
        }
    private val certificates = SignInCertificates(device)

    @Before
    fun setUp() = Dispatchers.setMain(UnconfinedTestDispatcher())

    @After
    fun tearDown() = Dispatchers.resetMain()

    @Test
    fun `the server is shown the certificate chosen for it, without a question`() {
        certificates.begin("https://beam.test:8443/v1/auth/login", "viewer")

        assertEquals(serverKey, answerTo("BEAM.test.", 8443))
        assertNull(certificates.question.value)
        assertFalse(
            "KeyChain refuses the main thread",
            device.keyThreads.any { it == Looper.getMainLooper().thread },
        )
    }

    @Test
    fun `an identity provider is shown only what the viewer picks for it`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")

        val request = ask("login.test", 443)
        assertEquals(
            "login.test" to 443,
            certificates.question.value?.let { it.host to it.port },
        )
        certificates.onChosen("work")

        assertEquals(providerKey, request.outcome())
        assertEquals("asked once a sign-in", providerKey, answerTo("login.test", 443))
    }

    @Test
    fun `another port of the server is not the server`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")

        val request = ask("beam.test", 9443)
        assertEquals(9443, certificates.question.value?.port)
        certificates.onChosen(null)

        assertNull(request.outcome())
    }

    @Test
    fun `the next sign-in asks about the identity provider again`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        val first = ask("login.test", 443)
        certificates.onChosen("work")
        // Its key is read off the main thread: left running, it would come back
        // to `Dispatchers.Main` while `tearDown` resets it.
        assertEquals(providerKey, first.outcome())

        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        ask("login.test", 443)

        assertEquals("login.test", certificates.question.value?.host)
    }

    @Test
    fun `a page that has gone is not answered, nor asked about`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        val request = ask("login.test", 443)

        certificates.end()
        certificates.onChosen("work")

        assertNull(certificates.question.value)
        assertFalse("its view is destroyed", request.isAnswered)
    }

    @Test
    fun `the next sign-in is not held up by a question the last one left open`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        ask("login.test", 443)
        certificates.end()

        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        val request = ask("other.test", 443)
        assertEquals("other.test", certificates.question.value?.host)
        certificates.onChosen("work")

        assertEquals(providerKey, request.outcome())
    }

    @Test
    fun `a certificate gone from the device leaves the page without one`() {
        certificates.begin("https://beam.test/v1/auth/login", "viewer")
        device.remove("viewer")

        assertNull(answerTo("beam.test", 443))
    }

    private fun ask(
        host: String,
        port: Int,
    ) = PageRequest(host, port).also(certificates::answer)

    private fun answerTo(
        host: String,
        port: Int,
    ) = ask(host, port).outcome()

    private fun key(): PrivateKey = KeyPairGenerator.getInstance("EC").generateKeyPair().private

    /** A page waiting to hear which certificate to show. */
    private class PageRequest(
        private val host: String,
        private val port: Int,
    ) : ClientCertRequest() {
        private val answered = CompletableDeferred<PrivateKey?>()

        val isAnswered: Boolean get() = answered.isCompleted

        /** The key the page went on with, or null when it went on without. */
        fun outcome(): PrivateKey? = runBlocking { withTimeout(ANSWER_WITHIN_MS) { answered.await() } }

        override fun getKeyTypes(): Array<String>? = null

        override fun getPrincipals(): Array<Principal>? = null

        override fun getHost(): String = host

        override fun getPort(): Int = port

        override fun proceed(
            privateKey: PrivateKey?,
            chain: Array<out X509Certificate>?,
        ) {
            answered.complete(privateKey)
        }

        override fun ignore() {
            answered.complete(null)
        }

        override fun cancel(): Unit = error("cancelling is remembered by the WebView for the host")
    }

    private companion object {
        const val ANSWER_WITHIN_MS = 10_000L
    }
}
