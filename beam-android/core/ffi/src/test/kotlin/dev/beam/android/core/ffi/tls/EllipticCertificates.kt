package dev.beam.android.core.ffi.tls

import okhttp3.tls.HeldCertificate
import java.io.ByteArrayInputStream
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec
import java.time.Duration
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import javax.security.auth.x500.X500Principal

/**
 * A client certificate over [curve], signed by this P-256 authority.
 *
 * Encoded here because [HeldCertificate.Builder] cannot: it drops the zero
 * from the names of P-384 and P-521 (`1.3.132.0.34` and `.35`), and nothing
 * can then read the key.
 */
internal fun HeldCertificate.issueElliptic(curve: String): HeldCertificate {
    val keys = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec(curve)) }.generateKeyPair()
    val now = Instant.now()
    val signedWith = der(SEQUENCE, der(OBJECT_IDENTIFIER, ECDSA_WITH_SHA256))
    val body =
        der(
            SEQUENCE,
            der(INTEGER, byteArrayOf(1)),
            signedWith,
            certificate.subjectX500Principal.encoded,
            der(SEQUENCE, time(now - Duration.ofHours(1)), time(now + Duration.ofHours(1))),
            X500Principal("CN=$curve").encoded,
            keys.public.encoded,
        )
    val signature =
        Signature.getInstance("SHA256withECDSA").run {
            initSign(keyPair.private)
            update(body)
            sign()
        }
    val encoded = der(SEQUENCE, body, signedWith, der(BIT_STRING, byteArrayOf(0), signature))
    val issued = CertificateFactory.getInstance("X.509").generateCertificate(ByteArrayInputStream(encoded))
    return HeldCertificate(keys, issued as X509Certificate)
}

private const val INTEGER = 0x02
private const val BIT_STRING = 0x03
private const val OBJECT_IDENTIFIER = 0x06
private const val GENERALIZED_TIME = 0x18
private const val SEQUENCE = 0x30

/** The longest content whose length is written in one byte. */
private const val SHORT_LENGTH = 0x7F

/** `1.2.840.10045.4.3.2`. */
private val ECDSA_WITH_SHA256 = byteArrayOf(0x2A, 0x86.toByte(), 0x48, 0xCE.toByte(), 0x3D, 4, 3, 2)

private fun time(at: Instant): ByteArray =
    der(
        GENERALIZED_TIME,
        DateTimeFormatter
            .ofPattern("yyyyMMddHHmmss'Z'")
            .withZone(ZoneOffset.UTC)
            .format(at)
            .toByteArray(),
    )

/** One value: its tag, its length in as few bytes as hold it, and [parts]. */
private fun der(
    tag: Int,
    vararg parts: ByteArray,
): ByteArray {
    val content = parts.fold(ByteArray(0), ByteArray::plus)
    val length =
        if (content.size <= SHORT_LENGTH) {
            byteArrayOf(content.size.toByte())
        } else {
            val digits =
                content.size
                    .toBigInteger()
                    .toByteArray()
                    .dropWhile { it == 0.toByte() }
            byteArrayOf((SHORT_LENGTH + 1 + digits.size).toByte()) + digits
        }
    return byteArrayOf(tag.toByte()) + length + content
}
