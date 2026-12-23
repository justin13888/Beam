package dev.beam.android.e2e

import android.annotation.SuppressLint
import okhttp3.OkHttpClient
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

/**
 * The tests' own HTTP client: it trusts the stack's one certificate and
 * nothing else, and follows no redirect by itself.
 *
 * Its own, rather than the app's, because what it does -- approving a sign-in
 * as the person at a browser, reading back what the server recorded -- is
 * exactly what the app must not be the one to do.
 */
internal fun stackClient(): OkHttpClient {
    val trust = StackCertificateTrust(E2eStack.certificateSha256)
    val tls = SSLContext.getInstance("TLS").apply { init(null, arrayOf(trust), null) }
    return OkHttpClient
        .Builder()
        .sslSocketFactory(tls.socketFactory, trust)
        .followRedirects(false)
        .followSslRedirects(false)
        .callTimeout(30, TimeUnit.SECONDS)
        .build()
}

internal const val HTTP_OK: Int = 200
internal const val HTTP_ACCEPTED: Int = 202

/**
 * Accepts the certificate whose SHA-256 is [sha256Hex] and refuses every
 * other. The hostname is still verified, by OkHttp, against its SAN.
 */
@SuppressLint("CustomX509TrustManager")
private class StackCertificateTrust(
    private val sha256Hex: String,
) : X509TrustManager {
    override fun checkServerTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
    ) {
        val leaf = chain?.firstOrNull() ?: throw CertificateException("the server presented no certificate")
        val digest =
            MessageDigest
                .getInstance("SHA-256")
                .digest(leaf.encoded)
                .joinToString("") { "%02X".format(it) }
        if (!digest.equals(sha256Hex, ignoreCase = true)) {
            throw CertificateException("not the e2e stack's certificate: $digest")
        }
    }

    override fun checkClientTrusted(
        chain: Array<out X509Certificate>?,
        authType: String?,
    ): Unit = throw CertificateException("this client accepts no client certificates")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}
