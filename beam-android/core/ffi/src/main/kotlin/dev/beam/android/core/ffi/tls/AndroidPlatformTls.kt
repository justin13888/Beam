package dev.beam.android.core.ffi.tls

import uniffi.beam_client_core.ClientIdentity
import uniffi.beam_client_core.ClientKeyScheme
import uniffi.beam_client_core.PlatformTls
import uniffi.beam_client_core.PlatformTlsException
import java.io.ByteArrayInputStream
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import java.security.PublicKey
import java.security.Signature
import java.security.cert.CertificateException
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import javax.net.ssl.TrustManagerFactory
import javax.net.ssl.X509TrustManager

/**
 * This device's certificates, as the core asks for them during a handshake.
 *
 * The core calls it on threads of its own, never the main one.
 */
internal class AndroidPlatformTls(
    private val certificates: DeviceCertificates,
    trustManager: () -> X509TrustManager = ::platformTrustManager,
) : PlatformTls {
    private val trust: X509TrustManager by lazy(trustManager)

    /**
     * Android's verdict on the chain: its own authorities and the ones the
     * viewer installed, as `network_security_config.xml` admits both.
     *
     * [host] is left to the core, which checks it before asking: the platform
     * judges a chain, not a name.
     */
    override fun verifyServer(
        chain: List<ByteArray>,
        host: String,
    ) {
        try {
            val factory = CertificateFactory.getInstance("X.509")
            val certificates =
                chain.map { der -> factory.generateCertificate(ByteArrayInputStream(der)) as X509Certificate }
            trust.checkServerTrusted(certificates.toTypedArray(), UNKNOWN_KEY_EXCHANGE)
        } catch (untrusted: CertificateException) {
            throw PlatformTlsException.Untrusted(untrusted.toString())
        }
    }

    override fun identity(alias: String): ClientIdentity {
        val chain =
            certificates.chain(alias)?.takeIf { it.isNotEmpty() }
                ?: throw PlatformTlsException.IdentityUnavailable("the device returned no certificate")
        return ClientIdentity(
            chain = chain.map(X509Certificate::getEncoded),
            schemes = schemesOf(chain.first().publicKey),
        )
    }

    override fun sign(
        alias: String,
        scheme: ClientKeyScheme,
        message: ByteArray,
    ): ByteArray {
        val key =
            certificates.privateKey(alias)
                ?: throw PlatformTlsException.IdentityUnavailable("the device returned no key")
        return try {
            Signature.getInstance(scheme.algorithm()).run {
                initSign(key)
                update(message)
                sign()
            }
        } catch (refused: GeneralSecurityException) {
            throw PlatformTlsException.SigningFailed(refused.toString())
        } catch (refused: ProviderException) {
            // How the keystore reports a key it holds and will not use.
            throw PlatformTlsException.SigningFailed(refused.toString())
        }
    }

    private companion object {
        /** What a trust manager is told when the key exchange is not known to the caller. */
        const val UNKNOWN_KEY_EXCHANGE = "UNKNOWN"

        const val P256_BITS = 256
        const val P384_BITS = 384

        fun schemesOf(key: PublicKey): List<ClientKeyScheme> =
            when {
                key is ECPublicKey -> {
                    when (key.params.curve.field.fieldSize) {
                        P256_BITS -> listOf(ClientKeyScheme.ECDSA_P256_SHA256)
                        P384_BITS -> listOf(ClientKeyScheme.ECDSA_P384_SHA384)
                        else -> emptyList()
                    }
                }

                key.algorithm == "RSA" -> {
                    listOf(
                        ClientKeyScheme.RSA_PSS_SHA256,
                        ClientKeyScheme.RSA_PSS_SHA384,
                        ClientKeyScheme.RSA_PSS_SHA512,
                        ClientKeyScheme.RSA_PKCS1_SHA256,
                        ClientKeyScheme.RSA_PKCS1_SHA384,
                        ClientKeyScheme.RSA_PKCS1_SHA512,
                    )
                }

                else -> {
                    emptyList()
                }
            }

        /** Android's names; its PSS ones already mean the salt and mask TLS asks for. */
        fun ClientKeyScheme.algorithm(): String =
            when (this) {
                ClientKeyScheme.ECDSA_P256_SHA256 -> "SHA256withECDSA"
                ClientKeyScheme.ECDSA_P384_SHA384 -> "SHA384withECDSA"
                ClientKeyScheme.RSA_PSS_SHA256 -> "SHA256withRSA/PSS"
                ClientKeyScheme.RSA_PSS_SHA384 -> "SHA384withRSA/PSS"
                ClientKeyScheme.RSA_PSS_SHA512 -> "SHA512withRSA/PSS"
                ClientKeyScheme.RSA_PKCS1_SHA256 -> "SHA256withRSA"
                ClientKeyScheme.RSA_PKCS1_SHA384 -> "SHA384withRSA"
                ClientKeyScheme.RSA_PKCS1_SHA512 -> "SHA512withRSA"
            }
    }
}

private fun platformTrustManager(): X509TrustManager {
    val factory = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
    factory.init(null as KeyStore?)
    return factory.trustManagers.filterIsInstance<X509TrustManager>().first()
}
