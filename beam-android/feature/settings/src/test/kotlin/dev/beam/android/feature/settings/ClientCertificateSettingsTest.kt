package dev.beam.android.feature.settings

import dev.beam.android.core.ffi.sentence
import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.FakeSessionRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem

/** Changing and forgetting the certificate this device shows the active server. */
@OptIn(ExperimentalCoroutinesApi::class)
class ClientCertificateSettingsTest {
    private val dispatcher = StandardTestDispatcher()
    private val server = Fixtures.server()
    private val servers = FakeServerRepository(listOf(server), restored = true)

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun TestScope.settings(): SettingsViewModel =
        SettingsViewModel(FakePreferencesRepository(), servers, FakeSessionRepository(), FakeDownloadRepository())
            .also { testScheduler.advanceUntilIdle() }

    private fun TestScope.choose(
        model: SettingsViewModel,
        alias: String?,
    ) {
        model.chooseClientCertificate()
        model.onClientCertificateChosen(alias)
        testScheduler.advanceUntilIdle()
    }

    @Test
    fun `the chosen certificate is kept, shown, and offered first the next time`() =
        runTest {
            val model = settings()

            choose(model, "viewer")

            assertEquals("viewer", servers.clientCertificate(server.id))
            assertEquals("viewer", model.state.value.clientCertificate)
            assertNull(model.state.value.error)
            model.chooseClientCertificate()
            assertEquals(
                "viewer",
                model.state.value.clientCertificateQuestion
                    ?.current,
            )
        }

    @Test
    fun `closing the picker keeps the certificate that was chosen`() =
        runTest {
            val model = settings()
            choose(model, "viewer")

            choose(model, null)

            assertEquals("viewer", servers.clientCertificate(server.id))
            assertNull(model.state.value.clientCertificateQuestion)
        }

    @Test
    fun `a certificate the server refuses says so at once`() =
        runTest {
            servers.demandedCertificate = "viewer"
            val model = settings()

            choose(model, "someone-else")

            val host =
                java.net
                    .URI(server.id)
                    .host
                    .orEmpty()
            assertEquals(
                BeamException.ClientCertificateRejected(host, ClientCertificateProblem.Refused).sentence(),
                model.state.value.error,
            )
        }

    @Test
    fun `a choice that could not be saved says so, forgetting one included`() =
        runTest {
            val model = settings()
            val full = BeamException.Storage("no space left")
            servers.failWith = full

            choose(model, "viewer")
            assertEquals(full.sentence(), model.state.value.error)

            model.clearError()
            model.forgetClientCertificate()
            testScheduler.advanceUntilIdle()
            assertEquals(full.sentence(), model.state.value.error)
        }

    @Test
    fun `a server that cannot be reached says nothing about the choice`() =
        runTest {
            val model = settings()
            servers.failOnce = BeamException.Network("offline", true)

            choose(model, "viewer")

            assertEquals("viewer", model.state.value.clientCertificate)
            assertNull(model.state.value.error)
        }

    @Test
    fun `a forgotten certificate is no longer shown`() =
        runTest {
            val model = settings()
            choose(model, "viewer")

            model.forgetClientCertificate()
            testScheduler.advanceUntilIdle()

            assertNull(servers.clientCertificate(server.id))
            assertNull(model.state.value.clientCertificate)
        }
}
