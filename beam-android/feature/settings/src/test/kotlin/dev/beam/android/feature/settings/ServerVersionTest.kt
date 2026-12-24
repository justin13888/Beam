package dev.beam.android.feature.settings

import dev.beam.android.core.testing.FakePreferencesRepository
import dev.beam.android.core.testing.FakeServerRepository
import dev.beam.android.core.testing.FakeSessionRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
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

/** The connected server's version, as Settings reads it. */
@OptIn(ExperimentalCoroutinesApi::class)
class ServerVersionTest {
    private val dispatcher = StandardTestDispatcher()

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private fun server() = FakeServerRepository(listOf(Fixtures.server()), restored = true)

    private fun viewModel(servers: FakeServerRepository) =
        SettingsViewModel(
            FakePreferencesRepository(),
            servers,
            FakeSessionRepository(),
            FakeDownloadRepository(),
        )

    @Test
    fun `the server's version is shown once it answers`() =
        runTest {
            val servers = server().apply { version = "0.2.0-rc.1" }
            val model = viewModel(servers)
            assertNull(model.state.value.serverVersion)

            testScheduler.advanceUntilIdle()

            assertEquals("0.2.0-rc.1", model.state.value.serverVersion)
        }

    @Test
    fun `a server that does not answer leaves its version unknown and the account shown`() =
        runTest {
            val servers = server().apply { failOnce = BeamException.Network("unreachable", true) }
            val model = viewModel(servers)
            testScheduler.advanceUntilIdle()

            assertNull(model.state.value.serverVersion)
            assertNotNull(model.state.value.user)
        }
}
