package dev.beam.android.feature.auth

import android.content.Intent
import androidx.core.net.toUri
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.beam.android.core.testing.BrowserLogin
import dev.beam.android.core.testing.DeviceLoginEnding
import dev.beam.android.core.testing.FakeServerRepository
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** Signing in through the system browser (ADR-0024): when it is used, and how it comes back. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(AndroidJUnit4::class)
class SystemBrowserSignInTest {
    private val links = SignInLinks()
    private val servers = FakeServerRepository().apply { signsInThroughBrowser = true }

    @Before
    fun setUp() {
        Dispatchers.setMain(StandardTestDispatcher())
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.connected(browser: BrowserAvailability = PhoneWithBrowser): AuthViewModel {
        val viewModel = AuthViewModel(servers, browser, FakeDownloadRepository(), links)
        testScheduler.advanceUntilIdle()
        viewModel.onAddressChange("beam.example.com")
        viewModel.connect()
        testScheduler.advanceUntilIdle()
        return viewModel
    }

    private fun TestScope.comeBackWith(link: String) {
        links.offer(Intent(Intent.ACTION_VIEW, link.toUri()))
        testScheduler.advanceUntilIdle()
    }

    // ─── Which browser ───────────────────────────────────────────────────────

    @Test
    fun `a phone signs in through its own browser where the server allows it`() =
        runTest {
            val state = connected().state.value

            assertEquals(SystemBrowserLogin(BrowserLogin.URL), state.browserLogin)
            assertNull("one browser at a time", state.loginUrl)
            assertFalse(state.isConnecting)
        }

    @Test
    fun `the in-app browser is kept for a server that is too old`() =
        runTest {
            servers.signsInThroughBrowser = false
            val state = connected().state.value

            assertNull(state.browserLogin)
            assertNotNull(state.loginUrl)
        }

    @Test
    fun `the in-app browser is kept for a server trusted by its fingerprint`() =
        runTest {
            // The system browser knows nothing of the fingerprint and would refuse it.
            val server = servers.addServer("beam.example.com", null)
            servers.trustCertificate(server.id, "AA:BB")
            val state = connected().state.value

            assertNull(state.browserLogin)
            assertEquals(listOf("AA:BB"), state.trustedFingerprints)
        }

    @Test
    fun `the in-app browser is kept for a phone with no browser of its own`() =
        runTest {
            val state = connected(browser = { true }).state.value

            assertNull(state.browserLogin)
            assertNotNull(state.loginUrl)
        }

    @Test
    fun `a browser that will not open falls back to the in-app one`() =
        runTest {
            val viewModel = connected()
            viewModel.onSystemBrowserOpened(false)
            testScheduler.advanceUntilIdle()

            assertNull(viewModel.state.value.browserLogin)
            assertNotNull(viewModel.state.value.loginUrl)
        }

    // ─── Coming back ─────────────────────────────────────────────────────────

    @Test
    fun `the link it comes back with signs in to the server it was for`() =
        runTest {
            val viewModel = connected()
            viewModel.onSystemBrowserOpened(true)
            comeBackWith(BrowserLogin.LINK)

            assertTrue(viewModel.state.value.isSignedIn)
            assertNull(viewModel.state.value.browserLogin)
        }

    @Test
    fun `a link that arrives before the screen does is kept for it`() =
        runTest {
            // The system ended the app while the browser was in front.
            connected()
            val restarted = SignInLinks()
            restarted.offer(Intent(Intent.ACTION_VIEW, BrowserLogin.LINK.toUri()))

            val viewModel = AuthViewModel(servers, PhoneWithBrowser, FakeDownloadRepository(), restarted)
            testScheduler.advanceUntilIdle()

            assertTrue(viewModel.state.value.isSignedIn)
        }

    @Test
    fun `a link another app made up says why and leaves the sign-in open`() =
        runTest {
            val viewModel = connected()
            viewModel.onSystemBrowserOpened(true)
            comeBackWith("net.justinchung.beam://sign-in?code=forged")

            assertNotNull(viewModel.state.value.error)
            assertNotNull(viewModel.state.value.browserLogin)

            comeBackWith(BrowserLogin.LINK)
            assertTrue(viewModel.state.value.isSignedIn)
        }

    @Test
    fun `a link nobody is waiting for changes nothing`() =
        runTest {
            val viewModel = AuthViewModel(servers, PhoneWithBrowser, FakeDownloadRepository(), links)
            comeBackWith(BrowserLogin.LINK)

            assertEquals(AuthUiState(), viewModel.state.value)
        }

    @Test
    fun `opening the app from the recent apps list does not replay its link`() =
        runTest {
            val viewModel = connected()
            links.offer(
                Intent(Intent.ACTION_VIEW, BrowserLogin.LINK.toUri())
                    .addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY),
            )
            testScheduler.advanceUntilIdle()

            assertFalse(viewModel.state.value.isSignedIn)
        }

    // ─── While it is out ─────────────────────────────────────────────────────

    @Test
    fun `it opens once and then only when asked, on the same sign-in`() =
        runTest {
            val viewModel = connected()
            viewModel.onSystemBrowserOpened(true)
            assertEquals(SystemBrowserLogin(BrowserLogin.URL, isOpened = true), viewModel.state.value.browserLogin)

            viewModel.reopenSystemBrowser()
            assertEquals(SystemBrowserLogin(BrowserLogin.URL, isOpened = false), viewModel.state.value.browserLogin)
        }

    @Test
    fun `the viewer can take a code instead, or give up`() =
        runTest {
            servers.deviceLogin = DeviceLoginEnding.Unanswered
            val viewModel = connected()
            viewModel.signInWithCode()
            testScheduler.advanceUntilIdle()
            assertNull(viewModel.state.value.browserLogin)
            assertNotNull(viewModel.state.value.devicePrompt)
            viewModel.onDeviceLoginCancelled()

            viewModel.connect()
            testScheduler.advanceUntilIdle()
            viewModel.onSignInCancelled()
            assertNull(viewModel.state.value.browserLogin)
        }

    private object PhoneWithBrowser : BrowserAvailability {
        override fun hasUsableBrowser(): Boolean = true

        override fun hasSystemBrowser(): Boolean = true
    }
}
