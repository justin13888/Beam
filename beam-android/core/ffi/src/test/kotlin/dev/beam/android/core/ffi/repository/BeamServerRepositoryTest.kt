package dev.beam.android.core.ffi.repository

import dev.beam.android.core.ffi.R
import dev.beam.android.core.ffi.di.FfiProvidesModule
import dev.beam.android.core.ffi.storage.DataStoreFiles
import dev.beam.android.core.ffi.storage.DataStoreKeyValueStore
import dev.beam.android.core.ffi.storage.softwareCipher
import dev.beam.android.core.ffi.tls.InstalledCertificates
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.BeforeClass
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import uniffi.beam_client_core.BeamClient
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.KeyValueStore
import uniffi.beam_client_core.ServerSummary
import uniffi.beam_client_core.SessionState
import uniffi.beam_client_core.StorageException
import java.io.File
import java.util.concurrent.atomic.AtomicInteger

/**
 * The server registry through the real core: the generated UniFFI bindings,
 * over JNA, into the host build of `libbeam_client_core`, storing through the
 * DataStore store a phone uses. Nothing here is a double.
 *
 * Under Robolectric, though the flow needs no Android framework class, like
 * every other test here that loads the core. Its sandbox has a class loader of
 * its own, so a plain test in the same process loads a second copy of the
 * bindings, and the library calls back into whichever copy registered last: the
 * other's calls then never return.
 */
@RunWith(RobolectricTestRunner::class)
@OptIn(ExperimentalCoroutinesApi::class)
class BeamServerRepositoryTest {
    @get:Rule
    val files = DataStoreFiles()

    @Test
    fun `the registry round trips through the bindings and datastore`() =
        runTest {
            val client = BeamClient(DataStoreKeyValueStore(files.open(), softwareCipher()))
            val repository = BeamServerRepository(client, ServerChanges(client))
            val published = mutableListOf<List<ServerSummary>>()
            backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { repository.servers.toList(published) }

            assertEquals("nothing is published before the registry is read", 0, published.size)
            assertEquals(emptyList<ServerSummary>(), repository.restore())
            assertEquals("restoring publishes what it read", listOf(emptyList<ServerSummary>()), published)

            val added = repository.addServer("beam.example.com", "Home")
            assertEquals(listOf(added), published.last())
            assertTrue("a new server is the active one", added.isActive)
            assertEquals(SessionState.LoggedOut, added.state)

            repository.trustCertificate(added.id, FINGERPRINT)
            assertEquals("trusting a certificate changes nothing listed, so nothing is published", 2, published.size)
            assertEquals(listOf(FINGERPRINT), repository.trustedCertificates(added.id))
            client.close()

            // A cold start: a new core over a new DataStore on the same file.
            val restarted = BeamClient(DataStoreKeyValueStore(files.reopen(), softwareCipher()))
            val again = BeamServerRepository(restarted, ServerChanges(restarted))

            assertEquals(listOf(added), again.restore())
            assertEquals("the pin outlives the process", listOf(FINGERPRINT), again.trustedCertificates(added.id))
            assertEquals(added, again.activeServer())
            restarted.close()
        }

    /**
     * The core the app is given: a server Android would block the artwork,
     * sign-in page and playback of is refused while the address is still on
     * screen, for the reason it is refused.
     */
    @Test
    fun `an http address is refused by the core the app runs on`() =
        runTest {
            val client =
                FfiProvidesModule.beamClient(
                    DataStoreKeyValueStore(files.open(), softwareCipher()),
                    InstalledCertificates(emptyMap()),
                )
            val repository = BeamServerRepository(client, ServerChanges(client))

            val refused = runCatching { repository.addServer("http://beam.example.com", null) }.exceptionOrNull()

            assertTrue("$refused", refused is BeamException.PlainHttpRefused)
            assertEquals(uiText(R.string.error_plain_http_refused), (refused as BeamException).toFailure().message)
            assertEquals(emptyList<ServerSummary>(), client.listServers())
            client.close()
        }

    /**
     * The process can be started by the download service, the widget and a
     * screen at once. Each gets the stored servers, and they are read once: a
     * second read would rebuild every server under calls already in flight.
     */
    @Test
    fun `everyone who asks at start gets the stored servers from one read`() =
        runTest {
            val stored = storedServer()
            val storage = ReadCounter(DataStoreKeyValueStore(files.reopen(), softwareCipher()))
            val client = BeamClient(storage)
            val repository = BeamServerRepository(client, ServerChanges(client))

            val answers =
                withContext(Dispatchers.Default) { List(8) { async { repository.restore() } }.awaitAll() }

            assertEquals(List(8) { listOf(stored.id) }, answers.map { known -> known.map { it.id } })
            assertEquals(1, storage.registryReads)

            val added = repository.addServer("cabin.example.com", "Cabin")
            assertEquals(
                "and what changed since is answered from memory",
                setOf(stored.id, added.id),
                repository.restore().map { it.id }.toSet(),
            )
            assertEquals(1, storage.registryReads)
            client.close()
        }

    @Test
    fun `a registry that could not be read is read again by the next to ask`() =
        runTest {
            val stored = storedServer()
            val storage = ReadCounter(DataStoreKeyValueStore(files.reopen(), softwareCipher()))
            storage.failNext = true
            val client = BeamClient(storage)
            val repository = BeamServerRepository(client, ServerChanges(client))

            assertTrue(runCatching { repository.restore() }.exceptionOrNull() is BeamException.Storage)
            assertEquals(listOf(stored.id), repository.restore().map { it.id })
            client.close()
        }

    @Test
    fun `adding a known server before anything was read keeps what was stored for it`() =
        runTest {
            val stored = storedServer()
            val client = BeamClient(DataStoreKeyValueStore(files.reopen(), softwareCipher()))
            val repository = BeamServerRepository(client, ServerChanges(client))

            val added = repository.addServer("https://beam.example.com", null)

            assertEquals("Home", added.displayName)
            assertEquals(listOf(FINGERPRINT), repository.trustedCertificates(stored.id))
            client.close()
        }

    /** A server an earlier run of the app stored, with a certificate accepted for it. */
    private suspend fun storedServer(): ServerSummary {
        val earlier = BeamClient(DataStoreKeyValueStore(files.open(), softwareCipher()))
        val stored = earlier.addServer("beam.example.com", "Home")
        earlier.trustCertificate(stored.id, FINGERPRINT)
        earlier.close()
        return stored
    }

    /** The real store, counting how often the server list is read from it. */
    private class ReadCounter(
        private val inner: KeyValueStore,
    ) : KeyValueStore by inner {
        private val reads = AtomicInteger()
        val registryReads: Int get() = reads.get()
        var failNext = false

        override suspend fun listKeys(prefix: String): List<String> {
            if (failNext) {
                failNext = false
                throw StorageException.Unavailable("the disk is busy")
            }
            reads.incrementAndGet()
            return inner.listKeys(prefix)
        }
    }

    @Test
    fun `adding the same address twice lists one server`() =
        runTest {
            val client = BeamClient(DataStoreKeyValueStore(files.open(), softwareCipher()))
            val repository = BeamServerRepository(client, ServerChanges(client))
            repository.restore()

            val first = repository.addServer("beam.example.com", null)
            val second = repository.addServer("https://beam.example.com/", null)

            assertEquals(first.id, second.id)
            assertEquals(listOf(first.id), client.listServers().map { it.id })
            client.close()
        }

    @Test
    fun `forgetting a server is published and survives a restart`() =
        runTest {
            val client = BeamClient(DataStoreKeyValueStore(files.open(), softwareCipher()))
            val repository = BeamServerRepository(client, ServerChanges(client))
            val published = mutableListOf<List<ServerSummary>>()
            backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) { repository.servers.toList(published) }
            repository.restore()
            val home = repository.addServer("beam.example.com", "Home")
            val cabin = repository.addServer("cabin.example.com", "Cabin")

            repository.removeServer(home.id)

            assertEquals(listOf(cabin.id), published.last().map { it.id })
            client.close()
            val restarted = BeamClient(DataStoreKeyValueStore(files.reopen(), softwareCipher()))
            assertEquals(listOf(cabin.id), restarted.restore().map { it.id })
            restarted.close()
        }

    private companion object {
        const val FINGERPRINT = "AA:BB:CC:DD"

        /**
         * Fails, never skips, when the host library is missing: a test that
         * quietly does not run is indistinguishable from one that passes.
         * Gradle builds it (`:core:ffi:hostCoreLibrary`) and points
         * `jna.library.path` at it; outside Gradle, run `mise run core:host`.
         */
        @BeforeClass
        @JvmStatic
        fun theHostCoreIsBuilt() {
            val directory = System.getProperty("jna.library.path")
            if (directory == null) {
                fail("jna.library.path is unset; run the tests through Gradle")
                return
            }
            val built =
                File(directory).listFiles().orEmpty().any { it.name.startsWith("libbeam_client_core.") }
            if (!built) fail("no libbeam_client_core in $directory; run `mise run core:host`")
        }
    }
}
