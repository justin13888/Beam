package dev.beam.android.core.media.http

import dev.beam.android.core.ffi.tls.DeviceCertificates
import java.net.InetAddress
import java.net.Socket
import java.security.Principal
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.cert.X509Certificate
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509KeyManager
import javax.net.ssl.X509TrustManager

/** A device with no client certificates to offer. */
internal object NoDeviceCertificates : DeviceCertificates {
    override fun chain(alias: String): List<X509Certificate>? = null

    override fun privateKey(alias: String): PrivateKey? = null
}

/**
 * The client certificate the viewer chose for a server, for any TLS stack
 * that asks for one.
 *
 * Read from the device at each handshake rather than kept, as the core does:
 * the viewer can take the certificate off the device while the app runs. The
 * read blocks, and handshakes never happen on the main thread.
 *
 * It answers whoever asks. [OriginBoundSocketFactory] is what keeps it to the
 * server it was chosen for.
 */
internal class ClientCertificateKeyManager(
    private val certificates: DeviceCertificates,
    private val alias: String,
) : X509ExtendedKeyManager() {
    // The authorities the server names are passed over, as in the core: the
    // viewer picked this certificate for this server.
    private fun aliasFor(keyTypes: Array<out String>?): String? =
        alias.takeIf {
            val keyType =
                certificates
                    .chain(alias)
                    ?.firstOrNull()
                    ?.publicKey
                    ?.algorithm
            keyType != null && keyTypes.orEmpty().any { it.equals(keyType, ignoreCase = true) }
        }

    override fun chooseClientAlias(
        keyTypes: Array<out String>?,
        issuers: Array<out Principal>?,
        socket: Socket?,
    ): String? = aliasFor(keyTypes)

    override fun chooseEngineClientAlias(
        keyTypes: Array<out String>?,
        issuers: Array<out Principal>?,
        engine: SSLEngine?,
    ): String? = aliasFor(keyTypes)

    override fun getClientAliases(
        keyType: String?,
        issuers: Array<out Principal>?,
    ): Array<String>? = aliasFor(keyType?.let { arrayOf(it) })?.let { arrayOf(it) }

    override fun getCertificateChain(alias: String?): Array<X509Certificate>? =
        alias?.let(certificates::chain)?.toTypedArray()

    override fun getPrivateKey(alias: String?): PrivateKey? = alias?.let(certificates::privateKey)

    override fun getServerAliases(
        keyType: String?,
        issuers: Array<out Principal>?,
    ): Array<String>? = null

    override fun chooseServerAlias(
        keyType: String?,
        issuers: Array<out Principal>?,
        socket: Socket?,
    ): String? = null
}

/**
 * TLS sockets that hold [identity] on a connection to [host] and [port], and
 * nothing on any other.
 *
 * Decided when the socket is opened, from the address OkHttp is connecting
 * to, so a redirect that leaves the server opens a socket with no key in it to
 * offer. A key manager that looked at the handshake instead would depend on
 * each TLS stack reporting its peer before it has one.
 */
internal class OriginBoundSocketFactory(
    trust: X509TrustManager,
    identity: X509KeyManager,
    host: String,
    private val port: Int,
) : SSLSocketFactory() {
    private val host = TofuTrustManager.canonicalHost(host)
    private val anonymous = TofuTrustManager.socketFactory(trust)
    private val identified =
        SSLContext
            .getInstance("TLS")
            .apply { init(arrayOf(identity), arrayOf(trust), SecureRandom()) }
            .socketFactory

    private fun towards(
        host: String?,
        port: Int,
    ): SSLSocketFactory {
        val isServer = host != null && port == this.port && TofuTrustManager.canonicalHost(host) == this.host
        return if (isServer) identified else anonymous
    }

    override fun createSocket(
        socket: Socket?,
        host: String?,
        port: Int,
        autoClose: Boolean,
    ): Socket = towards(host, port).createSocket(socket, host, port, autoClose)

    override fun createSocket(
        host: String?,
        port: Int,
    ): Socket = towards(host, port).createSocket(host, port)

    override fun createSocket(
        host: String?,
        port: Int,
        localHost: InetAddress?,
        localPort: Int,
    ): Socket = towards(host, port).createSocket(host, port, localHost, localPort)

    // An address says nothing of the name it was reached by.
    override fun createSocket(
        host: InetAddress?,
        port: Int,
    ): Socket = anonymous.createSocket(host, port)

    override fun createSocket(
        address: InetAddress?,
        port: Int,
        localAddress: InetAddress?,
        localPort: Int,
    ): Socket = anonymous.createSocket(address, port, localAddress, localPort)

    override fun getDefaultCipherSuites(): Array<String> = anonymous.defaultCipherSuites

    override fun getSupportedCipherSuites(): Array<String> = anonymous.supportedCipherSuites
}
