package dev.beam.android.core.ffi.tls

import dev.beam.android.core.ffi.storage.DataStoreFiles
import dev.beam.android.core.ffi.storage.DataStoreKeyValueStore
import dev.beam.android.core.ffi.storage.softwareCipher
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.TlsVersion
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
import uniffi.beam_client_core.ClientKeyScheme
import uniffi.beam_client_core.PlatformTlsException
import java.security.InvalidKeyException
import java.security.KeyPair
import java.security.PrivateKey
import java.security.ProviderException
import java.security.Security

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

    private val p384 = authority.issueElliptic("secp384r1")
    private val p521 = authority.issueElliptic("secp521r1")

    private val server = MockWebServer()

    @Before
    fun installKeystore() {
        Security.insertProviderAt(KeystoreProvider(), 1)
    }

    @After
    fun removeKeystore() = Security.removeProvider(KeystoreProvider.NAME)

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
        repeat(3) {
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

    private fun installed(key: (KeyPair) -> PrivateKey = KeyPair::getPrivate): DeviceCertificates =
        InstalledCertificates(mapOf("rsa" to rsa, "ec" to ec, "p384" to p384, "p521" to p521), key)

    /** This device, over a keystore that [refuses] some of the signatures asked of it. */
    private fun installedInKeystore(refuses: (algorithm: String) -> Exception?): DeviceCertificates =
        installed { keys -> KeystoreKey(keys.private, refuses) }

    private fun client(
        trusted: HeldCertificate = authority,
        certificates: DeviceCertificates = installed(),
    ): BeamClient {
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
    fun `rsa, p-256 and p-384 certificates of this device all let the core in`() =
        runBlocking {
            client().use { client ->
                val id = client.add()
                for ((alias, held) in listOf("rsa" to rsa, "ec" to ec, "p384" to p384)) {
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

    /**
     * What a phone whose secure hardware has no PSS depends on. The server
     * offers TLS 1.3 as well, where such a key can prove nothing.
     */
    @Test
    fun `an rsa key whose keystore refuses pss is met over tls 1_2`() =
        runBlocking {
            for (refusal in REFUSALS) {
                val certificates = installedInKeystore { if (it.endsWith("/PSS")) refusal() else null }
                client(certificates = certificates).use { client ->
                    val id = client.add()
                    client.setClientCertificate(id, "rsa")
                    client.probeServer(id)
                    client.removeServer(id)
                }

                val handshake = server.takeRequest().handshake
                assertEquals(TlsVersion.TLS_1_2, handshake?.tlsVersion)
                assertEquals(rsa.certificate, handshake?.peerCertificates?.first())
            }
        }

    @Test
    fun `a keystore that refuses a key says so in the core's terms`() {
        for (refusal in REFUSALS) {
            val tls = AndroidPlatformTls(installedInKeystore { refusal() })

            assertThrows(PlatformTlsException.SigningFailed::class.java) {
                tls.sign("rsa", ClientKeyScheme.RSA_PSS_SHA256, byteArrayOf(1))
            }
        }
    }

    @Test
    fun `an installed certificate whose key cannot sign is not called missing`() {
        val refused = installedInKeystore { ProviderException("unsupported purpose") }
        for ((alias, certificates) in listOf("p521" to installed(), "rsa" to refused)) {
            client(certificates = certificates).use { client ->
                val id = runBlocking { client.add() }

                val rejected =
                    assertThrows(BeamException.ClientCertificateRejected::class.java) {
                        runBlocking { client.setClientCertificate(id, alias) }
                    }

                assertEquals(alias, ClientCertificateProblem.Unusable, rejected.reason)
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
        /** The two ways a keystore turns a signature down. */
        val REFUSALS =
            listOf<() -> Exception>(
                { InvalidKeyException("unsupported padding mode") },
                { ProviderException("unsupported padding mode") },
            )

        const val HEALTHY =
            """{"status":"healthy","version":"0.2.0","uptime_secs":1,"checked_at":"2026-01-01T00:00:00Z",""" +
                """"checks":{"database":{"status":"ok","detail":null}}}"""
    }
}
