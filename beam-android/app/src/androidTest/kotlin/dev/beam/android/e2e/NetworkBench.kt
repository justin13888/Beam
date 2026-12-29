package dev.beam.android.e2e

import android.content.ComponentName
import android.os.Bundle
import android.os.SystemClock
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.beam.android.MainActivity
import dev.beam.android.core.media.session.PlaybackService
import dev.beam.android.testing.dex.ADMIN
import dev.beam.android.testing.dex.DexBrowser
import org.junit.Assume.assumeNotNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import dev.beam.android.R as AppR

/**
 * One play of one title for `mise run perf:network android` (#691), over
 * whatever network its host has put the server on: scripts/netbench says which,
 * starts this once for each play, and reads the numbers from what it reports.
 *
 * Not a journey. It measures and asserts nothing, and is skipped by every run
 * that does not name a title to play. The app is driven as a viewer drives it as
 * far as pressing play; from there the times come from the app's own player,
 * since what the screen says is only read every so often.
 */
@RunWith(AndroidJUnit4::class)
class NetworkBench {
    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()

    @Test
    fun play() {
        val title = InstrumentationRegistry.getArguments().getString("beamBenchTitle")
        assumeNotNull(title)
        val app = AppDriver(compose, Screens("netbench"))
        app.waitUntil("the app to open", AppDriver.NETWORK_TIMEOUT_MS) {
            app.isAskingForServer() || app.exists(app.tab(AppR.string.nav_home)) || isPermissionPromptShown()
        }
        if (isPermissionPromptShown()) allowLocalNetworkIfAsked()
        if (app.isAskingForServer()) app.signIn(E2eStack.serverA, ADMIN, DexBrowser(e2eStackClient()))
        app.waitFor(app.tab(AppR.string.nav_home), AppDriver.NETWORK_TIMEOUT_MS)
        app.allowSoftwareDecoding()
        app.openTitle(title!!)

        val timings = Timings()
        val player = controller(timings)

        val pressed = SystemClock.elapsedRealtime()
        app.click(app.playAction())
        val first = awaitPicture(timings)
        watch()
        val sought = seek(player, timings)
        val resumed = awaitPicture(timings)
        watch()
        val stalls = timings.stalls(SystemClock.elapsedRealtime())

        instrumentation.sendStatus(
            0,
            Bundle().apply {
                putString(
                    "netbench",
                    """{"start":${first?.minus(pressed)},"seek":${resumed?.minus(sought)},""" +
                        """"stalls":${stalls.size},"stalled":${stalls.sum()}}""",
                )
            },
        )
    }

    // Every wait is the compose rule's: the screen draws, and so the player is
    // opened, only while the rule is asked for something.

    private fun awaitPicture(timings: Timings): Long? {
        val deadline = SystemClock.elapsedRealtime() + PICTURE_TIMEOUT_MS
        compose.waitUntil(PICTURE_TIMEOUT_MS * 2) {
            timings.pictureAt != null || SystemClock.elapsedRealtime() >= deadline
        }
        return timings.pictureAt
    }

    private fun watch() {
        val deadline = SystemClock.elapsedRealtime() + PLAYED_MS
        compose.waitUntil(PLAYED_MS * 2) { SystemClock.elapsedRealtime() >= deadline }
    }

    /** The app's own player, by the session it publishes for its notification. */
    private fun controller(timings: Timings): MediaController {
        val context = instrumentation.targetContext
        val service = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        val connecting =
            MediaController
                .Builder(context, service)
                .setApplicationLooper(context.mainLooper)
                .buildAsync()
        return connecting.get().also { instrumentation.runOnMainSync { it.addListener(timings) } }
    }

    private fun seek(
        player: MediaController,
        timings: Timings,
    ): Long {
        instrumentation.runOnMainSync {
            timings.sought()
            player.seekTo(SEEK_TO_MS)
        }
        return SystemClock.elapsedRealtime()
    }

    /** When the player showed a picture, and when it ran out of film. */
    private class Timings : Player.Listener {
        @Volatile var pictureAt: Long? = null
            private set

        @Volatile private var isPlaying = false
        private var stalledSince: Long? = null
        private val stalls = mutableListOf<Long>()

        /** The next picture is a seek's, and waiting for it is no stall. */
        @Synchronized
        fun sought() {
            end(SystemClock.elapsedRealtime())
            pictureAt = null
            isPlaying = false
        }

        override fun onRenderedFirstFrame() {
            if (pictureAt == null) pictureAt = SystemClock.elapsedRealtime()
        }

        @Synchronized
        override fun onPlaybackStateChanged(state: Int) {
            val now = SystemClock.elapsedRealtime()
            when (state) {
                Player.STATE_READY -> {
                    end(now)
                    isPlaying = true
                }

                Player.STATE_BUFFERING -> {
                    if (isPlaying) stalledSince = now
                }
            }
        }

        private fun end(now: Long) {
            stalledSince?.let { stalls += now - it }
            stalledSince = null
        }

        /** How long each stall lasted, one still going included. */
        @Synchronized
        fun stalls(now: Long): List<Long> {
            end(now)
            return stalls.toList()
        }
    }

    private companion object {
        // As scripts/netbench/bench.mjs has them for the browser.
        const val PLAYED_MS = 20_000L
        const val SEEK_TO_MS = 90_000L
        const val PICTURE_TIMEOUT_MS = 90_000L
    }
}
