package dev.beam.android.core.ffi.tls

import okhttp3.tls.HeldCertificate
import java.security.PrivateKey
import java.security.cert.X509Certificate

/** A device with these client certificates installed, by alias. */
internal class InstalledCertificates(
    private val held: Map<String, HeldCertificate>,
) : DeviceCertificates {
    override fun chain(alias: String): List<X509Certificate>? = held[alias]?.let { listOf(it.certificate) }

    override fun privateKey(alias: String): PrivateKey? = held[alias]?.keyPair?.private
}
