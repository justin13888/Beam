package dev.beam.android.core.ffi.tls

import dev.beam.android.core.ffi.storage.DataStoreFiles
import dev.beam.android.core.ffi.storage.DataStoreKeyValueStore
import dev.beam.android.core.ffi.storage.softwareCipher
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import uniffi.beam_client_core.BeamClient
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.ClientCertificateProblem

/**
 * The core meeting a server with a private authority that asks for a client
 * certificate, through the bindings and Android's side of them: the real core
 * makes the handshake, and calls back here for the server's verdict and for
 * every signature.
 *
 * Under Robolectric for Conscrypt, whose names for the PSS signatures are the
 * ones Android uses.
 */
@RunWith(RobolectricTestRunner::class)
class AndroidPlatformTlsTest {
    @get:Rule
    val files = DataStoreFiles()

    private val authority = HeldCertificate.Builder().certificateAuthority(0).build()
    private val rsa =
        HeldCertificate
            .Builder()
            .signedBy(authority)
            .rsa2048()
            .build()
    private val ec =
        HeldCertificate
            .Builder()
            .signedBy(authority)
            .ecdsa256()
            .build()

    private val server = MockWebServer()

    @Before
    fun startServer() {
        val own =
            HeldCertificate
                .Builder()
                .signedBy(authority)
                .addSubjectAlternativeName("127.0.0.1")
                .build()
        val handshake =
            HandshakeCertificates
                .Builder()
                .heldCertificate(own)
                .addTrustedCertificate(authority.certificate)
                .build()
        server.useHttps(handshake.sslSocketFactory())
        server.requireClientAuth()
        repeat(2) {
            server.enqueue(
                MockResponse
                    .Builder()
                    .code(200)
                    .setHeader("Content-Type", "application/json")
                    .body(HEALTHY)
                    .build(),
            )
        }
        server.start()
    }

    @After
    fun stopServer() = server.close()

    private fun client(trusted: HeldCertificate = authority): BeamClient {
        val certificates = InstalledCertificates(mapOf("rsa" to rsa, "ec" to ec))
        val trust =
            HandshakeCertificates
                .Builder()
                .addTrustedCertificate(trusted.certificate)
                .build()
                .trustManager
        return BeamClient.withPlatformTls(
            DataStoreKeyValueStore(files.open(), softwareCipher()),
            AndroidPlatformTls(certificates) { trust },
        )
    }

    private suspend fun BeamClient.add(): String = addServer("https://127.0.0.1:${server.port}", null).id

    @Test
    fun `rsa and ec certificates of this device both let the core in`() =
        runBlocking {
            client().use { client ->
                val id = client.add()
                for ((alias, held) in listOf("rsa" to rsa, "ec" to ec)) {
                    client.setClientCertificate(id, alias)
                    client.probeServer(id)

                    val presented =
                        server
                            .takeRequest()
                            .handshake
                            ?.peerCertificates
                            ?.first()
                    assertEquals(alias, held.certificate, presented)
                }
            }
        }

    @Test
    fun `a certificate the device does not hold is refused where it is chosen`() {
        client().use { client ->
            val id = runBlocking { client.add() }

            val refused =
                assertThrows(BeamException.ClientCertificateRejected::class.java) {
                    runBlocking { client.setClientCertificate(id, "removed") }
                }

            assertEquals(ClientCertificateProblem.Unavailable, refused.reason)
            assertThrows(BeamException.ClientCertificateRequired::class.java) { runBlocking { client.probeServer(id) } }
        }
    }

    @Test
    fun `an authority this device does not know leaves the certificate to the viewer`() {
        val stranger = HeldCertificate.Builder().certificateAuthority(0).build()
        client(trusted = stranger).use { client ->
            val id = runBlocking { client.add() }

            assertThrows(BeamException.UntrustedCertificate::class.java) { runBlocking { client.probeServer(id) } }
        }
    }

    private companion object {
        const val HEALTHY =
            """{"status":"healthy","version":"0.2.0","uptime_secs":1,"checked_at":"2026-01-01T00:00:00Z",""" +
                """"checks":{"database":{"status":"ok","detail":null}}}"""
    }
}
