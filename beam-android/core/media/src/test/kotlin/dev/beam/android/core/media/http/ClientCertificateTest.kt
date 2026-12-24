package dev.beam.android.core.media.http

import dev.beam.android.core.testing.FakeDeviceCertificates
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.HttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.TlsVersion
import okhttp3.tls.HandshakeCertificates
import okhttp3.tls.HeldCertificate
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.beam_client_core.ServerHttpConfig
import java.io.IOException
import java.net.InetAddress
import java.security.cert.X509Certificate

/**
 * Who the client certificate is shown to, over real handshakes: the server it
 * was chosen for, and nobody a redirect leads to.
 */
class ClientCertificateTest {
    private val authority =
        HeldCertificate
            .Builder()
            .certificateAuthority(0)
            .build()
    private val serverCertificate =
        HeldCertificate
            .Builder()
            .signedBy(authority)
            .addSubjectAlternativeName(HOST)
            .addSubjectAlternativeName(OTHER_HOST)
            .build()
    private val clientCertificate =
        HeldCertificate
            .Builder()
            .signedBy(authority)
            .commonName("viewer")
            .build()
    private val rsaCertificate =
        HeldCertificate
            .Builder()
            .signedBy(authority)
            .commonName("viewer")
            .rsa2048()
            .build()
    private val device =
        FakeDeviceCertificates().apply {
            install(ALIAS, clientCertificate.keyPair.private, listOf(clientCertificate.certificate))
            install(RSA_ALIAS, rsaCertificate.keyPair.private, listOf(rsaCertificate.certificate))
        }

    private val server = MockWebServer()
    private val elsewhere = MockWebServer()

    @After
    fun tearDown() {
        server.close()
        elsewhere.close()
    }

    @Test
    fun `the server is shown the certificate chosen for it`() {
        for ((alias, expected) in mapOf(ALIAS to clientCertificate, RSA_ALIAS to rsaCertificate)) {
            MockWebServer().use { asking ->
                asking.startAsking(required = true)
                asking.enqueue(MockResponse.Builder().body("ok").build())

                client(asking, alias).get(asking.url("/", HOST).toString())

                assertEquals(expected.certificate, asking.shownCertificate())
            }
        }
    }

    @Test
    fun `a server that insists is not reached without a certificate`() {
        server.startAsking(required = true)
        server.enqueue(MockResponse.Builder().body("ok").build())

        val outcome = runCatching { client(server, alias = null).get(server.url("/", HOST).toString()) }

        assertTrue("$outcome", outcome.exceptionOrNull() is IOException)
        assertEquals(0, server.requestCount)
    }

    @Test
    fun `another host a redirect leads to is not offered the certificate`() {
        redirectFromServerTo(OTHER_HOST)
    }

    @Test
    fun `another port of the same host is not offered the certificate`() {
        redirectFromServerTo(HOST)
    }

    /** Follow a redirect to [elsewhere] by the name [host]; it asks for a certificate and must get none. */
    private fun redirectFromServerTo(host: String) {
        server.startAsking(required = true)
        elsewhere.startAsking(required = false)
        val destination = elsewhere.url("/poster", host).toString()
        server.enqueue(
            MockResponse
                .Builder()
                .code(302)
                .addHeader("Location", destination)
                .build(),
        )
        elsewhere.enqueue(MockResponse.Builder().body("ok").build())

        client(server, ALIAS).get(server.url("/", HOST).toString())

        assertNotNull("the server itself was shown it", server.shownCertificate())
        assertNull("nobody else was", elsewhere.shownCertificate())
    }

    @Test
    fun `a certificate taken off the device is no longer shown`() {
        server.startAsking(required = false)
        server.enqueue(MockResponse.Builder().body("ok").build())
        device.remove(ALIAS)

        client(server, ALIAS).get(server.url("/", HOST).toString())

        assertNull(server.shownCertificate())
    }

    @Test
    fun `a key that cannot sign for TLS 1_3 is used over TLS 1_2`() {
        server.startAsking(required = true)
        server.enqueue(MockResponse.Builder().body("ok").build())

        client(server, RSA_ALIAS, needsTls12 = true).get(server.url("/", HOST).toString())

        assertEquals(TlsVersion.TLS_1_2, server.takeRequest().handshake?.tlsVersion)
    }

    @Test
    fun `one handshake serves every request to the server`() {
        server.startAsking(required = true)
        repeat(2) { server.enqueue(MockResponse.Builder().body("ok").build()) }
        val factory = factory()

        for (session in listOf("first", "second")) {
            factory
                .forServer(config(server, ALIAS).copy(headers = mapOf("Cookie" to session)))
                .get(server.url("/", HOST).toString())
        }

        assertEquals(server.takeRequest().connectionIndex, server.takeRequest().connectionIndex)
    }

    private fun client(
        server: MockWebServer,
        alias: String?,
        needsTls12: Boolean = false,
    ): OkHttpClient = factory().forServer(config(server, alias, needsTls12))

    private fun config(
        server: MockWebServer,
        alias: String?,
        needsTls12: Boolean = false,
    ) = ServerHttpConfig(
        baseUrl = server.url("/", HOST).toString(),
        headers = emptyMap(),
        trustedFingerprints = emptyList(),
        host = HOST,
        clientCertificateAlias = alias,
        clientCertificateNeedsTls12 = needsTls12,
    )

    private fun factory(): BeamHttpClientFactory {
        val trust =
            HandshakeCertificates
                .Builder()
                .addTrustedCertificate(authority.certificate)
                .build()
        val shared =
            BeamHttpClientFactory
                .shared()
                .newBuilder()
                .sslSocketFactory(trust.sslSocketFactory(), trust.trustManager)
                .build()
        return BeamHttpClientFactory(shared, RecordingPinPolicy(false), device, platform = { trust.trustManager })
    }

    private fun MockWebServer.startAsking(required: Boolean) {
        useHttps(
            HandshakeCertificates
                .Builder()
                .heldCertificate(serverCertificate, authority.certificate)
                .addTrustedCertificate(authority.certificate)
                .build()
                .sslSocketFactory(),
        )
        if (required) requireClientAuth() else requestClientAuth()
        start(InetAddress.getByName(HOST), 0)
    }

    private fun MockWebServer.shownCertificate(): X509Certificate? =
        takeRequest().handshake?.peerCertificates?.firstOrNull() as X509Certificate?

    /** A server URL that names its host as given, rather than by reverse lookup. */
    private fun MockWebServer.url(
        path: String,
        host: String,
    ): HttpUrl =
        url(path)
            .newBuilder()
            .host(host)
            .build()

    private fun OkHttpClient.get(url: String) {
        newCall(Request.Builder().url(url).build()).execute().use { assertEquals(200, it.code) }
    }

    private companion object {
        const val HOST = "localhost"
        const val OTHER_HOST = "127.0.0.1"
        const val ALIAS = "viewer"
        const val RSA_ALIAS = "viewer-rsa"
    }
}
