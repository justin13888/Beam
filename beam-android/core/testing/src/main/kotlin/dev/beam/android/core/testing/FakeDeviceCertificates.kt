package dev.beam.android.core.testing

import dev.beam.android.core.ffi.tls.DeviceCertificates
import java.security.PrivateKey
import java.security.cert.X509Certificate

/** A device with the client certificates [install] gave it, each usable until it is [remove]d. */
public class FakeDeviceCertificates : DeviceCertificates {
    private val installed = mutableMapOf<String, Pair<PrivateKey, List<X509Certificate>>>()

    /** The threads a key was asked for on: `KeyChain` refuses the main one. */
    public val keyThreads: MutableList<Thread> = mutableListOf()

    /** Install a certificate under [alias], with this app allowed to use it. */
    public fun install(
        alias: String,
        key: PrivateKey,
        chain: List<X509Certificate>,
    ) {
        installed[alias] = key to chain
    }

    /** Take a certificate off the device. */
    public fun remove(alias: String) {
        installed -= alias
    }

    override fun chain(alias: String): List<X509Certificate>? = installed[alias]?.second

    override fun privateKey(alias: String): PrivateKey? {
        keyThreads += Thread.currentThread()
        return installed[alias]?.first
    }
}
