package dev.beam.android

import android.content.ComponentCallbacks2
import java.io.File
import java.io.IOException

/**
 * Whether passing a trim of [level] on would abort the process in WebView's
 * library, going by this process's [statm] (`/proc/self/statm`).
 *
 * WebView 141 to 154 answers the background trim, from Android 14 on, by
 * measuring the process as resident minus shared pages, and aborts when that is
 * negative. It does so in any process that has used a WebView, even one since
 * destroyed, so after a browser sign-in (#606). Some kernels do count more
 * shared than resident memory, the x86_64 emulator's with 16 KB pages among
 * them.
 *
 * Chromium's bfef3278bc5a brought the abort, and 7cde02997c20 and 1016c3bbec08
 * end it in WebView 155. Remove this, and its caller, once no supported device
 * is left on an older one.
 */
internal fun abortsWebView(
    level: Int,
    statm: File,
): Boolean =
    level == ComponentCallbacks2.TRIM_MEMORY_BACKGROUND &&
        try {
            sharesMoreThanResident(statm.readText())
        } catch (_: IOException) {
            false
        }

/** Whether [statm] counts more shared than resident pages; false for anything that is not a `statm` line. */
internal fun sharesMoreThanResident(statm: String): Boolean {
    val pages = statm.trim().split(' ').map(String::toLongOrNull)
    val resident = pages.getOrNull(1) ?: return false
    val shared = pages.getOrNull(2) ?: return false
    return shared > resident
}
