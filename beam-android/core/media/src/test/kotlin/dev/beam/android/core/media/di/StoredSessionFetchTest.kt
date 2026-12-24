package dev.beam.android.core.media.di

import dev.beam.android.core.ffi.repository.ServerRepository
import dev.beam.android.core.media.download.InMemoryKeyValueStore
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.testing.FakeServerRepository
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.Request
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.GraphicsMode
import uniffi.beam_client_core.BeamClient
import uniffi.beam_client_core.ServerSummary

/**
 * A fetch in a process no screen has opened: the system restarted the download
 * service, or the launcher drew the widget. The app's own call factory, over
 * the real core and what a signed-in device has stored.
 *
 * It draws nothing. `@GraphicsMode(NATIVE)` puts it in the one Robolectric
 * sandbox every test here that builds a core has to share, for the reason
 * `DownloadRepositoryHarness` gives.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class StoredSessionFetchTest {
    private val beam = MockWebServer()

    @Before
    fun setUp() = beam.start()

    @After
    fun tearDown() = beam.close()

    @Test
    fun `the first fetch goes out under the stored session`() {
        val origin = beam.url("/").toString().trimEnd('/')
        val storage = InMemoryKeyValueStore()
        runBlocking {
            storage.put("servers/$origin", storedServer(origin))
            storage.put("active_server", origin)
            storage.putSecret("session/$origin", "opaque")
            storage.putSecret("identity/$origin", IDENTITY)
        }
        val client = BeamClient(storage)
        val calls =
            MediaModule.serverCallFactory(
                BeamHttpClientFactory(BeamHttpClientFactory.shared()),
                client,
                RegistryOf(client),
            )
        beam.enqueue(MockResponse(body = "media bytes"))

        calls.newCall(Request.Builder().url("$origin/v1/files/f1/download").build()).execute().close()

        assertEquals("__Host-beam_session=opaque", beam.takeRequest().headers["Cookie"])
        client.close()
    }

    /** The registry as the app's is: read through the core, on demand. */
    private class RegistryOf(
        private val client: BeamClient,
    ) : ServerRepository by FakeServerRepository() {
        override suspend fun restore(): List<ServerSummary> = client.restore()
    }

    private companion object {
        fun storedServer(origin: String) =
            """
            {"id":"$origin","display_name":"Home","base_url":"$origin",
             "added_at_unix":1767225600,"trusted_fingerprints":[]}
            """.trimIndent()

        const val IDENTITY =
            """{"id":"00000000-0000-0000-0000-0000000000a1","display_name":"Ada",
                "email":null,"is_admin":false,"avatar_url":null}"""
    }
}
