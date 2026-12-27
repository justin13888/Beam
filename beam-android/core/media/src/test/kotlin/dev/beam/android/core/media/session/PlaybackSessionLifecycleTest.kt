@file:UnstableApi

package dev.beam.android.core.media.session

import android.app.ActivityManager
import android.content.ComponentName
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Process
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaController
import androidx.media3.test.utils.TestExoPlayerBuilder
import androidx.media3.test.utils.robolectric.RobolectricUtil.runMainLooperUntil
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.media.download.CompletedDownload
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.media.player.DownloadCacheRule
import dev.beam.android.core.media.player.ExoBeamPlayer
import dev.beam.android.core.media.player.NeverSustained
import dev.beam.android.core.media.player.OfflinePlaybackTest
import dev.beam.android.core.media.player.ProgressReporter
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import uniffi.beam_client_core.BeamException

/**
 * When the media session exists: the real player, connector, service and
 * Media3 controllers, over a [ServiceHost] that runs the service as Android
 * would. The film is a download, so it really plays. Playing is the only thing
 * that brings the session up.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(application = PlaybackServiceApplication::class)
class PlaybackSessionLifecycleTest {
    private val application: PlaybackServiceApplication = ApplicationProvider.getApplicationContext()
    private val host = ServiceHost(application)
    private val exoPlayer: ExoPlayer =
        TestExoPlayerBuilder(application)
            .build()
            .also {
                application.player = it
                // The film is a second long; repeated, it never runs out mid-test.
                it.repeatMode = Player.REPEAT_MODE_ONE
            }

    private val playback = FakePlaybackRepository()
    private val scope = TestScope()

    @get:Rule val downloads = DownloadCacheRule()

    /** A film to play from disk, and the launcher activity its notification opens. */
    @Before
    fun setUp() {
        downloads.store(FILM, OfflinePlaybackTest.WAV)
        val launcher = ComponentName(application, "dev.beam.android.MainActivity")
        shadowOf(application.packageManager).run {
            addActivityIfNotPresent(launcher)
            addIntentFilterForActivity(
                launcher,
                IntentFilter(Intent.ACTION_MAIN).apply { addCategory(Intent.CATEGORY_LAUNCHER) },
            )
        }
    }

    @After
    fun tearDown() {
        // Unbinding is posted; a service left running would still hold the
        // process's one session when the next test starts its own.
        shadowOf(application.mainLooper).idle()
        exoPlayer.release()
    }

    /** Its reports and position ticker sit on [scope]'s clock, which moves only when a test advances it. */
    private fun player() =
        ExoBeamPlayer(
            context = application,
            exoPlayer = exoPlayer,
            repository = playback,
            telemetry = FakeTelemetryRepository(),
            clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
            downloadCache = downloads.cache,
            completedDownloads = { fileId -> CompletedDownload(fileId, FILM).takeUnless { fileId == MISSING } },
            scope = scope,
            sessions = ServicePlaybackSessionConnector(host),
            rebuffers = NeverSustained,
        )

    @Test
    fun `playing publishes a session over the app's player, with its notification`() =
        runBlocking<Unit> {
            val player = player()
            assertNull("nothing runs before the first play", host.service)

            player.play(REQUEST)
            runMainLooperUntil { host.notification() != null }

            assertSame(exoPlayer, host.sessions().single().player)
            assertFalse("the service holds the foreground", shadowOf(host.service).isForegroundStopped)
            player.stop()
        }

    @Test
    fun `a title that cannot play publishes no session`() =
        runBlocking<Unit> {
            playback.failWith = BeamException.NotFound("No playable files", "about:blank")
            val player = player()

            player.play(REQUEST.copy(fileId = MISSING))
            shadowOf(application.mainLooper).idle()

            assertNotNull(player.state.value.error)
            assertNull(host.service)
        }

    @Test
    fun `the next title plays on in the same session`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.sessions().isNotEmpty() }
            val session = host.sessions().single()

            player.play(REQUEST.copy(fileId = "file-2"))
            player.pause()
            player.resume()
            runMainLooperUntil { exoPlayer.isPlaying }

            assertSame(session, host.sessions().single())
            player.stop()
        }

    @Test
    fun `closing the player takes the session away and leaves the player usable`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.notification() != null }
            val service = host.service
            val controller = systemController()

            player.stop()
            shadowOf(application.mainLooper).idle()

            assertNull("the service is gone", host.service)
            assertFalse("and its session let go of every controller", controller.isConnected)
            assertFalse("the shared player outlives the service", exoPlayer.isReleased)

            player.play(REQUEST)
            runMainLooperUntil { host.notification() != null }
            assertNotSame(service, host.service)
            assertSame(exoPlayer, host.sessions().single().player)
            player.stop()
        }

    @Test
    fun `resuming brings back a session whose service went away`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.notification() != null }
            player.pause()
            host.kill()
            shadowOf(application.mainLooper).idle()
            assertNull(host.service)

            player.resume()
            runMainLooperUntil { host.sessions().isNotEmpty() }

            assertSame(exoPlayer, host.sessions().single().player)
            player.stop()
        }

    @Test
    fun `on a television a play key behind another app plays nothing`() =
        runBlocking<Unit> {
            shadowOf(application.packageManager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.sessions().isNotEmpty() }
            player.pause()
            val system = systemController()

            appIsAt(ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE)
            system.play()
            shadowOf(application.mainLooper).idle()
            assertFalse(exoPlayer.playWhenReady)

            appIsAt(ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND)
            system.play()
            runMainLooperUntil { exoPlayer.playWhenReady }

            // Pausing is never refused, wherever the app is.
            appIsAt(ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE)
            system.pause()
            runMainLooperUntil { !exoPlayer.playWhenReady }
            system.release()
            player.stop()
        }

    @Test
    fun `on a phone playback resumes from the lock screen with the app behind`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.sessions().isNotEmpty() }
            player.pause()
            val system = systemController()

            appIsAt(ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE)
            system.play()
            runMainLooperUntil { exoPlayer.playWhenReady }

            system.release()
            player.stop()
        }

    @Test
    fun `play starts the film again after its notification is dismissed`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.notification() != null }
            player.pause()
            host.dismissNotification()
            runMainLooperUntil { exoPlayer.playbackState == Player.STATE_IDLE }

            player.resume()

            runMainLooperUntil { exoPlayer.isPlaying }
            player.stop()
        }

    @Test
    fun `progress follows playing and pausing from the lock screen`() =
        runBlocking<Unit> {
            val player = player()
            player.play(REQUEST)
            runMainLooperUntil { host.sessions().isNotEmpty() }
            player.pause()
            scope.runCurrent()
            playback.reportedProgress.clear()
            val system = systemController()

            system.play()
            runMainLooperUntil { exoPlayer.playWhenReady }
            scope.advanceTimeBy(ProgressReporter.DEFAULT_SAMPLE_INTERVAL_MS + 1)
            assertEquals("the interval runs again", listOf(false), playback.reportedProgress.map { it.force })

            system.pause()
            runMainLooperUntil { !exoPlayer.playWhenReady }
            scope.runCurrent()
            assertEquals("and the pause is forced", listOf(false, true), playback.reportedProgress.map { it.force })
            system.release()
            player.stop()
        }

    /** What the notification, a headset and a television's play key act through. */
    private fun systemController(): MediaController {
        val connecting = MediaController.Builder(application, host.sessions().single().token).buildAsync()
        runMainLooperUntil { connecting.isDone }
        return connecting.get()
    }

    private fun appIsAt(importance: Int) {
        val process = ActivityManager.RunningAppProcessInfo(application.packageName, Process.myPid(), emptyArray())
        process.importance = importance
        shadowOf(application.getSystemService(ActivityManager::class.java)).setProcesses(listOf(process))
    }

    private companion object {
        const val FILM = "http://localhost/film"
        const val MISSING = "missing"
        val REQUEST = PlaybackRequest(mediaId = "movie-1", fileId = "file-1", title = "Le Samourai")
    }
}
