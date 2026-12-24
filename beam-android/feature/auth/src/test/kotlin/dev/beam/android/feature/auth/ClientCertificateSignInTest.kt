package dev.beam.android.feature.auth

import dev.beam.android.core.ffi.sentence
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem

/** Connecting to a server that asks this device for a client certificate. */
@OptIn(ExperimentalCoroutinesApi::class)
class ClientCertificateSignInTest {
    private val dispatcher = StandardTestDispatcher()
    private val servers = FakeServerRepository().apply { demandedCertificate = "viewer" }

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun TestScope.connected(): AuthViewModel {
        val viewModel = AuthViewModel(servers, { true }, FakeDownloadRepository())
        testScheduler.advanceUntilIdle()
        viewModel.onAddressChange("beam.example.com:8443")
        viewModel.connect()
        testScheduler.advanceUntilIdle()
        return viewModel
    }

    private fun TestScope.choose(
        viewModel: AuthViewModel,
        alias: String?,
    ) {
        viewModel.onClientCertificateChosen(alias)
        testScheduler.advanceUntilIdle()
    }

    @Test
    fun `a server that asks opens the picker, and the choice signs in without another tap`() =
        runTest {
            val viewModel = connected()

            val question =
                viewModel.state.value.clientCertificateNeed
                    ?.question
            assertEquals("beam.example.com" to 8443, question?.let { it.host to it.port })
            assertNull("the browser must not open on a page it cannot load", viewModel.state.value.loginUrl)

            choose(viewModel, "viewer")

            val state = viewModel.state.value
            assertNotNull(state.loginUrl)
            assertEquals("the browser is told which certificate to show", "viewer", state.clientCertificate)
            assertNull(state.clientCertificateNeed)
        }

    @Test
    fun `closing the picker explains, and choosing opens it again`() =
        runTest {
            val viewModel = connected()

            choose(viewModel, null)

            val need = viewModel.state.value.clientCertificateNeed
            assertNotNull("the way to choose stays on screen", need)
            assertNull(need?.question)

            viewModel.chooseClientCertificate()
            testScheduler.advanceUntilIdle()
            assertNotNull(
                viewModel.state.value.clientCertificateNeed
                    ?.question,
            )
        }

    @Test
    fun `a certificate the server refuses is explained and offered for another choice`() =
        runTest {
            val viewModel = connected()

            choose(viewModel, "someone-else")

            val refused = viewModel.state.value.clientCertificateNeed
            assertNull("the picker does not reopen by itself, or nobody would read why", refused?.question)
            assertEquals(
                BeamException
                    .ClientCertificateRejected(
                        "beam.example.com",
                        ClientCertificateProblem.Refused,
                    ).sentence(),
                refused?.reason,
            )

            viewModel.chooseClientCertificate()
            testScheduler.advanceUntilIdle()
            assertEquals(
                "the last choice is offered first",
                "someone-else",
                viewModel.state.value.clientCertificateNeed
                    ?.question
                    ?.current,
            )
            choose(viewModel, "viewer")
            assertNotNull(viewModel.state.value.loginUrl)
        }

    @Test
    fun `giving up leaves the reason on the address form`() =
        runTest {
            val viewModel = connected()
            choose(viewModel, null)
            val reason =
                viewModel.state.value.clientCertificateNeed
                    ?.reason

            viewModel.declineClientCertificate()

            val state = viewModel.state.value
            assertNull(state.clientCertificateNeed)
            assertNotNull(reason)
            assertEquals(reason, state.error)
        }

    @Test
    fun `a certificate refused only once signing in is under way asks again`() =
        runTest {
            val viewModel = connected()
            choose(viewModel, "viewer")
            servers.failOnce =
                BeamException.ClientCertificateRejected("beam.example.com", ClientCertificateProblem.Unavailable)

            viewModel.onSessionCookie("cookie")
            testScheduler.advanceUntilIdle()

            assertNotNull(viewModel.state.value.clientCertificateNeed)
            assertNull(viewModel.state.value.loginUrl)
        }
}
