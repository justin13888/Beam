package dev.beam.android.testing.certificates

import android.os.ParcelFileDescriptor
import androidx.test.platform.app.InstrumentationRegistry

/** Run [command] as the device's shell user and return what it printed, once it has finished. */
internal fun shellBytes(command: String): ByteArray {
    val output = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command)
    return ParcelFileDescriptor.AutoCloseInputStream(output).use { it.readBytes() }
}

internal fun shell(command: String): String = shellBytes(command).decodeToString().trim()
