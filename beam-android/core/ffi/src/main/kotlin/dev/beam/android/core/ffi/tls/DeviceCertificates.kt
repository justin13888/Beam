package dev.beam.android.core.ffi.tls

import android.app.Activity
import android.content.Context
import android.security.KeyChain
import android.security.KeyChainException
import kotlinx.coroutines.suspendCancellableCoroutine
import java.security.PrivateKey
import java.security.cert.X509Certificate
import kotlin.coroutines.resume

/**
 * The client certificates installed on this device that the viewer has let
 * this app use, by the alias the device knows each under.
 *
 * Both calls block on another process, and Android's `KeyChain` throws when
 * they are made on the main thread.
 */
public interface DeviceCertificates {
    /** The certificate and its issuers, leaf first; null when it is gone or no longer this app's to use. */
    public fun chain(alias: String): List<X509Certificate>?

    /** Its key, which signs in the device's keystore and cannot be exported; null as for [chain]. */
    public fun privateKey(alias: String): PrivateKey?
}

/** The device's own store, through [KeyChain]. */
internal class KeyChainCertificates(
    private val context: Context,
) : DeviceCertificates {
    override fun chain(alias: String): List<X509Certificate>? =
        read { KeyChain.getCertificateChain(context, alias)?.toList() }

    override fun privateKey(alias: String): PrivateKey? = read { KeyChain.getPrivateKey(context, alias) }

    /**
     * A certificate removed from the device reads as null on some releases
     * and as one of these on others; either way it cannot be used.
     */
    private fun <T : Any> read(get: () -> T?): T? =
        try {
            get()
        } catch (_: KeyChainException) {
            null
        } catch (_: SecurityException) {
            null
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            null
        }
}

/**
 * Ask the viewer, through Android's own certificate picker, which client
 * certificate to show [host]. Choosing one there is also what lets this app
 * use it.
 *
 * Every installed certificate is offered, whichever authorities the server
 * says it accepts: a terminator that names none, or names them wrongly, would
 * otherwise get an empty list with no word of why.
 *
 * @param current the alias to offer first, when one was chosen before.
 * @return the chosen alias, or null when the viewer chose none, which is also
 *   the answer when none is installed.
 */
public suspend fun chooseClientCertificate(
    activity: Activity,
    host: String,
    port: Int,
    current: String? = null,
): String? =
    suspendCancellableCoroutine { continuation ->
        KeyChain.choosePrivateKeyAlias(
            activity,
            { alias -> continuation.resume(alias) },
            null,
            null,
            host,
            port,
            current,
        )
    }
