package dev.beam.android.testing.certificates

import android.app.admin.DeviceAdminReceiver
import android.app.admin.DevicePolicyManager
import android.content.ComponentName
import android.content.Context
import androidx.test.platform.app.InstrumentationRegistry
import java.io.ByteArrayInputStream
import java.security.KeyFactory
import java.security.cert.CertificateFactory
import java.security.spec.PKCS8EncodedKeySpec

/**
 * This APK as the device's owner, which may put certificates in Android's own
 * store and take them out: what the person holding the phone does by hand in
 * its settings.
 */
public class DeviceOwner : DeviceAdminReceiver()

/** A client certificate `scripts/android-e2e.sh` generated, under the name Android lists it by. */
internal enum class ClientKey(
    val alias: String,
    val algorithm: String,
    private val file: String,
) {
    Rsa("Beam journey RSA", "RSA", "client-rsa"),
    Ec("Beam journey EC", "EC", "client-ec"),
    ;

    val certificateFile: String get() = "$file.crt.der"
    val keyFile: String get() = "$file.key.der"
}

/** The certificates on the device, by way of [DeviceOwner]. */
internal class CertificateStore {
    private val context: Context = InstrumentationRegistry.getInstrumentation().context
    private val owner = ComponentName(context, DeviceOwner::class.java)
    private val policy = context.getSystemService(DevicePolicyManager::class.java)
    private val directory =
        InstrumentationRegistry.getArguments().getString("beamCertificatesDir")
            ?: error("beamCertificatesDir is not set; run the journey with `mise run android:e2e`")

    /** Own the device, and install the private authority and every [ClientKey]. */
    fun install() {
        if (!policy.isDeviceOwnerApp(context.packageName)) {
            val answer = shell("dpm set-device-owner ${owner.flattenToShortString()}")
            check(policy.isDeviceOwnerApp(context.packageName)) { "could not own the device: $answer" }
        }
        check(policy.installCaCert(owner, read("ca.crt.der"))) { "the authority was not installed" }
        for (key in ClientKey.entries) {
            val certificate =
                CertificateFactory
                    .getInstance("X.509")
                    .generateCertificate(ByteArrayInputStream(read(key.certificateFile)))
            val private = KeyFactory.getInstance(key.algorithm).generatePrivate(PKCS8EncodedKeySpec(read(key.keyFile)))
            // Selectable by the user, and granted to nobody: the app gets it
            // only by its viewer picking it.
            val installed =
                policy.installKeyPair(
                    owner,
                    private,
                    arrayOf(certificate),
                    key.alias,
                    DevicePolicyManager.INSTALLKEY_SET_USER_SELECTABLE,
                )
            check(installed) { "${key.alias} was not installed" }
        }
    }

    /** Take [key] off the device. */
    fun remove(key: ClientKey) {
        check(policy.removeKeyPair(owner, key.alias)) { "${key.alias} was not removed" }
    }

    /** Leave the device as it was found. */
    fun clear() {
        if (!policy.isDeviceOwnerApp(context.packageName)) return
        for (key in ClientKey.entries) policy.removeKeyPair(owner, key.alias)
        policy.uninstallCaCert(owner, read("ca.crt.der"))
        shell("dpm remove-active-admin ${owner.flattenToShortString()}")
    }

    private fun read(name: String): ByteArray =
        shellBytes("cat $directory/$name").also { check(it.isNotEmpty()) { "$directory/$name is missing" } }
}
