package dev.beam.android.testing.certificates

import android.os.Build
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.beam.android.testing.dex.ADMIN
import dev.beam.android.testing.dex.DexBrowser
import dev.beam.android.testing.dex.stackClient
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assume.assumeNotNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.util.regex.Pattern

/**
 * The release app stays alive in the background after each kind of sign-in
 * (#606): through the system browser, and at a server trusted by its
 * certificate's fingerprint, where the in-app browser opens.
 *
 * About a minute after an app leaves the screen Android caches it and asks it
 * to trim its memory, which the in-app browser's library answers in the app's
 * own process. So each test signs in, goes to the launcher, asks for that trim,
 * and holds the app to one process for [beamBackgroundSeconds] -- time passing
 * is what is tested here, not something waited for.
 *
 * Run by `mise run android:release:background`, and skipped by `android:e2e`.
 */
@RunWith(AndroidJUnit4::class)
class BackgroundAfterSignInTest {
    private val arguments = InstrumentationRegistry.getArguments()
    private val beamBackgroundSeconds = arguments.getString("beamBackgroundSeconds")?.toLong()
    private val certificates by lazy(::CertificateStore)
    private val screen by lazy(::BeamScreen)

    @Before
    fun setUp() {
        assumeNotNull(beamBackgroundSeconds)
        shell("pm clear $APP")
        if (Build.VERSION.SDK_INT >= LOCAL_NETWORK_API) {
            // The app's, and this APK's own for reaching Dex.
            for (reaching in listOf(APP, InstrumentationRegistry.getInstrumentation().context.packageName)) {
                shell("pm grant $reaching android.permission.ACCESS_LOCAL_NETWORK")
            }
        }
        certificates.install()
        screen.restartApp()
    }

    @After
    fun tearDown() {
        if (beamBackgroundSeconds != null) certificates.clear()
    }

    @Test
    fun afterASystemBrowserSignInWithAClientCertificate() {
        screen.signInToPrivateServer(argument("beamPrivateServer"))
        screen.await(screen.labelled("nav_home"), "Home")

        staysAliveInTheBackground()
    }

    @Test
    fun afterADeviceCodeSignIn() {
        val code = leaveTheBrowserForACode()
        DexBrowser(stackClient(argument("beamCertificateSha256"))).approve(code, ADMIN)
        screen.await(screen.labelled("nav_home"), "Home")

        staysAliveInTheBackground()
    }

    @Test
    fun afterLeavingTheBrowserPartWay() {
        leaveTheBrowserForACode()

        staysAliveInTheBackground()
    }

    /** Connect to server A, and choose the code once its browser has opened. */
    private fun leaveTheBrowserForACode(): String {
        screen.connect(argument("beamServerA"))
        screen.await(screen.labelled("auth_trust_accept"), "the certificate prompt").click()
        screen.await(screen.labelled("auth_sign_in_with_code"), "the way in with a code").click()
        return screen.awaitText(USER_CODE, "the code")
    }

    private fun staysAliveInTheBackground() {
        val process = shell("pidof $APP")
        screen.home()
        // Android asks this of a cached app in its own time, and on some
        // versions not within the hold, so it is asked here first. An answer
        // is a refusal: the app was not in the background to be asked.
        assertEquals("the trim", "", shell("am send-trim-memory $APP BACKGROUND"))
        val until = SystemClock.elapsedRealtime() + checkNotNull(beamBackgroundSeconds) * MILLIS_PER_SECOND
        while (SystemClock.elapsedRealtime() < until) {
            assertEquals("the app's process", process, shell("pidof $APP"))
            SystemClock.sleep(LOOK_AGAIN_MS)
        }
    }

    private fun argument(name: String): String =
        checkNotNull(arguments.getString(name)) {
            "$name is not set; run this with `mise run android:release:background`"
        }

    private companion object {
        /** Android 17, which asks before an app may reach the local network (#552). */
        const val LOCAL_NETWORK_API = 37
        const val MILLIS_PER_SECOND = 1_000L
        const val LOOK_AGAIN_MS = 2_000L
        val USER_CODE: Pattern = Pattern.compile("[A-Z0-9]{4}-[A-Z0-9]{4}")
    }
}
