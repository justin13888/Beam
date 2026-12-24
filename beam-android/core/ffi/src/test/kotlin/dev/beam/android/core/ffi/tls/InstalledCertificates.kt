package dev.beam.android.core.ffi.tls

import okhttp3.tls.HeldCertificate
import java.security.KeyPair
import java.security.PrivateKey
import java.security.cert.X509Certificate

/** A device with these client certificates installed, by alias, whose keystore signs with [key] of each. */
internal class InstalledCertificates(
    private val held: Map<String, HeldCertificate>,
    private val key: (KeyPair) -> PrivateKey = KeyPair::getPrivate,
) : DeviceCertificates {
    override fun chain(alias: String): List<X509Certificate>? = held[alias]?.let { listOf(it.certificate) }

    override fun privateKey(alias: String): PrivateKey? = held[alias]?.keyPair?.let(key)
}
