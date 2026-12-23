package dev.beam.android.e2e

import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.beam.android.MainActivity
import dev.beam.android.testing.dex.ADMIN
import dev.beam.android.testing.dex.DexBrowser
import dev.beam.android.testing.dex.VIEWER
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import kotlin.math.abs
import dev.beam.android.R as AppR

/**
 * The app's core journeys, end to end: the real app -- its Hilt graph, its
 * Rust core, Media3 -- on a device, against two real Beam servers, Postgres
 * and Dex, started by `mise run android:e2e` (`scripts/android-e2e.sh`).
 *
 * Run in name order, as a viewer would meet them: the first signs in, and
 * the rest start signed in. Each still signs in itself when it finds the app
 * asking for a server, so any one of them runs alone.
 *
 * Every step is screenshotted for the UX review, into
 * `app/build/outputs/e2e-screens/`.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class JourneysTest {
    @get:Rule(order = 0)
    val compose = createAndroidComposeRule<MainActivity>()

    @get:Rule(order = 1)
    val failureScreen = FailureScreen()

    private val dex = DexBrowser(e2eStackClient())

    private fun driver(journey: String): AppDriver = AppDriver(compose, Screens(journey))

    /**
     * Signed in to server A, as the administrator.
     *
     * Each journey launches the activity afresh over the session the first
     * one stored. That should open on Home, but the shell picks its start
     * destination before the stored session is read and lands on sign-in
     * (#553), so until that is fixed a journey signs in again when asked.
     */
    private fun AppDriver.signedIn() {
        // Opened signed in without the local network permission, the app
        // asks for it before it shows anything (#552).
        waitUntil("the app to open") {
            isAskingForServer() || exists(tab(AppR.string.nav_home)) || isPermissionPromptShown()
        }
        if (isPermissionPromptShown()) allowLocalNetworkIfAsked()
        waitUntil("the app to open") { isAskingForServer() || exists(tab(AppR.string.nav_home)) }
        if (isAskingForServer()) signIn(E2eStack.serverA, ADMIN, dex)
        waitFor(tab(AppR.string.nav_home), AppDriver.NETWORK_TIMEOUT_MS)
        allowSoftwareDecoding()
    }

    @Test
    fun j1_deviceCodeSignIn() {
        val app = driver("1-sign-in")
        app.waitFor(
            hasText(app.string(dev.beam.android.feature.auth.R.string.auth_connect_title)),
            AppDriver.NETWORK_TIMEOUT_MS,
        )
        app.capture("connect")

        assertTrue(
            "the self-signed certificate is asked about before it is trusted",
            app.signIn(E2eStack.serverA, ADMIN, dex),
        )

        // Signed in is the catalog arriving: the server answers it only to a
        // session, and this is the session the device grant minted.
        app.waitFor(app.card(E2eStack.TITLE_A), AppDriver.NETWORK_TIMEOUT_MS)
        app.capture("home")
    }

    @Test
    fun j2_browseToTitle() {
        val app = driver("2-browse")
        app.signedIn()

        app.openTitle(E2eStack.TITLE_A)

        assertTrue("the detail page names the title", app.exists(hasText(E2eStack.TITLE_A, substring = true)))
    }

    @Test
    fun j3_playSeekBackgroundResume() {
        val app = driver("3-resume")
        val api = BeamApi(E2eStack.serverA, ADMIN)
        app.signedIn()
        app.openTitle(E2eStack.TITLE_A)

        app.click(app.playAction())
        app.awaitPlaying()
        app.pause()
        val started = app.positionSecs()
        app.capture("playing")

        app.skipForward()
        app.skipForward()
        app.waitUntil("the two skips to land") { app.positionSecs() >= started + SKIPPED_SECS }
        val stopped = app.positionSecs()
        app.capture("sought")

        pressHome()
        app.capture("home-screen")
        returnToApp()
        app.capture("returned")

        val restored = app.positionSecs()
        assertTrue(
            "the player is where it was left ($stopped s), not at $restored s",
            abs(restored - stopped) <= POSITION_TOLERANCE_SECS,
        )

        // And the server knows it: the position the app reported is the one a
        // second device would resume from. A broken progress report fails here.
        val recorded =
            eventually("the server to record the position", timeoutMs = 30_000) {
                api.resumePositionSecs(E2eStack.TITLE_A)?.takeIf { abs(it - stopped) <= POSITION_TOLERANCE_SECS }
            }
        app.closePlayer()
        app.waitFor(app.playAction())
        app.capture("closed")
        assertTrue("the server recorded $recorded s for $stopped s", abs(recorded - stopped) <= POSITION_TOLERANCE_SECS)
    }

    @Test
    fun j4_downloadAndPlayOffline() {
        val app = driver("4-offline")
        val api = BeamApi(E2eStack.serverA, ADMIN)
        app.signedIn()
        app.openTitle(E2eStack.TITLE_A)

        app.click(app.downloadAction())
        app.capture("download-started")
        app.click(app.tab(AppR.string.nav_downloads))
        app.waitFor(app.downloadedSection(), DOWNLOAD_TIMEOUT_MS)
        app.capture("downloaded")

        try {
            cutNetwork()
            eventually("the stack to be out of reach") { true.takeUnless { api.isReachable() } }
            app.capture("offline")

            app.click(hasText(E2eStack.TITLE_A, substring = true) and hasClickAction())
            app.awaitPlaying()
            app.pause()
            val first = app.positionSecs()
            app.capture("playing-offline")

            // Playing, from the file on the device: the position moves with
            // nothing on the other end of the network.
            // Each look pauses it to read the scrubber, which only shows while
            // paused for long, and plays on if it has not moved yet.
            app.resume()
            val later =
                eventually("offline playback to move on", timeoutMs = 60_000, intervalMs = 2_000) {
                    app.pause()
                    app.positionSecs().takeIf { it > first } ?: null.also { app.resume() }
                }
            app.capture("played-offline")
            assertTrue("offline playback moved from $first s to $later s", later > first)
        } finally {
            restoreNetwork()
        }
        eventually("the stack to be back in reach", timeoutMs = 60_000) { true.takeIf { api.isReachable() } }
    }

    @Test
    fun j5_addSecondServerAndSwitch() {
        val app = driver("5-servers")
        app.signedIn()

        app.openSettingsAt(app.addServerAction())
        app.capture("settings")
        app.click(app.addServerAction())
        assertTrue("B's certificate is asked about on its own", app.signIn(E2eStack.serverB, VIEWER, dex))

        // Signed in to B is B's catalog, and none of A's.
        app.waitFor(app.card(E2eStack.TITLE_B), AppDriver.NETWORK_TIMEOUT_MS)
        assertFalse("A's title is not on B's home", app.exists(app.card(E2eStack.TITLE_A)))
        app.capture("home-b")

        app.openSettingsAt(app.serverRow(E2eStack.serverA))
        app.capture("servers")
        app.click(app.serverRow(E2eStack.serverA))
        app.waitFor(app.card(E2eStack.TITLE_A), AppDriver.NETWORK_TIMEOUT_MS)
        assertFalse("B's title is not on A's home", app.exists(app.card(E2eStack.TITLE_B)))
        app.capture("home-a")

        // And back, with no second sign-in: B's session outlived the switch.
        app.openSettingsAt(app.serverRow(E2eStack.serverB))
        app.click(app.serverRow(E2eStack.serverB))
        app.waitFor(app.card(E2eStack.TITLE_B), AppDriver.NETWORK_TIMEOUT_MS)
        assertFalse("A's title is not on B's home", app.exists(app.card(E2eStack.TITLE_A)))
        app.capture("home-b-again")
    }

    private companion object {
        /** Two 30-second skips, less a second either way for rounding. */
        const val SKIPPED_SECS = 58L

        /** How far a restored or recorded position may sit from where it was left. */
        const val POSITION_TOLERANCE_SECS = 3L

        /** Ample for the three-minute fixture over the emulator's network. */
        const val DOWNLOAD_TIMEOUT_MS = 180_000L
    }
}
