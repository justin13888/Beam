package dev.beam.android.e2e

import android.os.ParcelFileDescriptor
import android.os.SystemClock
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.rules.TestWatcher
import org.junit.runner.Description

/**
 * The stack `scripts/android-e2e.sh` starts, as it tells the instrumentation.
 *
 * Every address is the one the emulator dials: its host's loopback is
 * `10.0.2.2`. The defaults are the script's own, so a run started from an IDE
 * against a stack the script left up needs only the certificate's fingerprint.
 */
internal object E2eStack {
    private fun argument(
        name: String,
        default: String? = null,
    ): String =
        InstrumentationRegistry.getArguments().getString(name)?.takeIf { it.isNotBlank() }
            ?: default
            ?: error("the instrumentation argument $name is not set; run the journeys with `mise run android:e2e`")

    /** The first server, where every journey but the last starts. */
    val serverA: String get() = argument("beamServerA", "https://10.0.2.2:8443")

    /** The second server, added and switched to by the multi-server journey. */
    val serverB: String get() = argument("beamServerB", "https://10.0.2.2:8444")

    /** Dex, behind the same TLS terminator as the servers. */
    val dex: String get() = argument("beamDex", "https://10.0.2.2:5558")

    /**
     * Dex's issuer, which every address Dex hands out starts with -- and which
     * the emulator cannot dial, so [DexBrowser] swaps it for [dex].
     */
    val issuer: String get() = argument("beamIssuer", "http://dex.beam.localhost:5556/dex")

    /** The SHA-256 of the stack's one self-signed certificate, in hex. */
    val certificateSha256: String get() = argument("beamCertificateSha256")

    /** Where each step's screenshot goes on the device. */
    val screensDir: String get() = argument("beamScreensDir", "/data/local/tmp/beam-e2e-screens")

    /**
     * The fixture title on [serverA]'s one library, as the server names it
     * from `Beam Android Journey (2026)/` -- the script renders it.
     */
    const val TITLE_A: String = "Beam Android Journey"

    /** The fixture title on [serverB]'s, which [serverA] does not have. */
    const val TITLE_B: String = "Beam Second Server"

    /** The library both servers declare (`BEAM_LIBRARIES`). */
    const val LIBRARY: String = "Films"
}

/** A Dex static user from `dex/config.yaml`. */
internal data class Account(
    val email: String,
    val password: String,
)

/** The static user in the `beam-admin` group. */
internal val ADMIN: Account = Account(email = "admin@beam.localhost", password = "password")

/** The static user in no group. */
internal val VIEWER: Account = Account(email = "user@beam.localhost", password = "password")

/**
 * Run [command] as the device's shell user and return what it printed.
 *
 * The shell user can do what the app cannot: write where a screenshot
 * outlives the app, and turn the network off.
 */
internal fun shell(command: String): String {
    val output = InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command)
    // Read to the end, which is also what waits for the command to finish.
    return ParcelFileDescriptor.AutoCloseInputStream(output).bufferedReader().use { it.readText() }
}

/**
 * Cut every network the device has. The emulator's only way to its host is
 * the network, so this is the stack gone as far as the app can tell.
 */
internal fun cutNetwork() {
    shell("cmd connectivity airplane-mode enable")
    shell("svc wifi disable")
    shell("svc data disable")
}

internal fun restoreNetwork() {
    shell("svc data enable")
    shell("svc wifi enable")
    shell("cmd connectivity airplane-mode disable")
}

/**
 * Each step's screenshot, named for its journey and its place in it:
 * `3-resume-05-sought.png`. Taken by the shell user, which sees what the
 * viewer sees -- the system UI included -- and writes where the file outlives
 * the app.
 */
internal class Screens(
    private val journey: String,
) {
    private var step = 0

    fun capture(name: String) {
        step += 1
        val file = "%s/%s-%02d-%s.png".format(E2eStack.screensDir, journey, step, name)
        shell("mkdir -p ${E2eStack.screensDir}")
        shell("screencap -p $file")
    }
}

/**
 * The screen as a journey failed on it, as `<test>-failed.png` beside the
 * steps' screenshots: the first thing to look at, and what no stack trace
 * says. Inside the compose rule, so the activity is still up when it is
 * taken.
 */
class FailureScreen : TestWatcher() {
    override fun failed(
        e: Throwable?,
        description: Description,
    ) {
        runCatching { shell("screencap -p ${E2eStack.screensDir}/${description.methodName}-failed.png") }
    }
}

/**
 * Ask [probe] until it answers non-null, for at most [timeoutMs].
 *
 * For state outside the app -- the server, the network -- which nothing in the
 * test can be notified of, so it is asked again every [intervalMs] until it
 * holds. Never a fixed wait: the first answer that holds ends it.
 */
internal fun <T : Any> eventually(
    what: String,
    timeoutMs: Long = 30_000,
    intervalMs: Long = 250,
    probe: () -> T?,
): T {
    val deadline = SystemClock.uptimeMillis() + timeoutMs
    var lastFailure: Throwable? = null
    while (true) {
        val answer =
            runCatching(probe)
                .onFailure { lastFailure = it }
                .getOrNull()
        if (answer != null) return answer
        if (SystemClock.uptimeMillis() >= deadline) {
            throw AssertionError("gave up after ${timeoutMs}ms waiting for $what", lastFailure)
        }
        SystemClock.sleep(intervalMs)
    }
}
