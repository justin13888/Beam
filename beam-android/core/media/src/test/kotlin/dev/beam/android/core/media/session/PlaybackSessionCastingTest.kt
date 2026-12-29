@file:UnstableApi

package dev.beam.android.core.media.session

import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.MediaController
import androidx.media3.test.utils.TestExoPlayerBuilder
import androidx.media3.test.utils.robolectric.RobolectricUtil.runMainLooperUntil
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.media.cast.Television
import org.junit.After
import org.junit.Assert.assertFalse
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Which player the notification and the lock screen drive as a television is connected and let go. */
@RunWith(RobolectricTestRunner::class)
@Config(application = PlaybackServiceApplication::class)
class PlaybackSessionCastingTest {
    private val application: PlaybackServiceApplication = ApplicationProvider.getApplicationContext()
    private val host = ServiceHost(application)
    private val connector = ServicePlaybackSessionConnector(host)
    private val exoPlayer: ExoPlayer = TestExoPlayerBuilder(application).build().also { application.player = it }

    @Before
    fun setUp() = application.addLauncher()

    @After
    fun tearDown() {
        exoPlayer.clearMediaItems()
        connector.close()
        // The process has one session, which the next test starts its own of.
        runMainLooperUntil { host.service == null }
        exoPlayer.release()
    }

    @Test
    fun `the lock screen drives the television while it plays, and the phone again after`() {
        exoPlayer.setMediaItem(FILM)
        connector.open()
        runMainLooperUntil { host.sessions().isNotEmpty() }
        val session = host.sessions().single()
        val connecting = MediaController.Builder(application, session.token).buildAsync()
        runMainLooperUntil { connecting.isDone }
        val lockScreen = connecting.get()
        val television = Television().apply { setMediaItem(FILM) }

        application.television.value = television
        runMainLooperUntil { session.player === television }
        lockScreen.play()
        runMainLooperUntil { television.playWhenReady }
        assertFalse("the phone stays quiet", exoPlayer.playWhenReady)

        application.television.value = null
        runMainLooperUntil { session.player === exoPlayer }
        lockScreen.play()
        runMainLooperUntil { exoPlayer.playWhenReady }
        lockScreen.release()
    }

    private companion object {
        val FILM = MediaItem.fromUri("http://localhost/film")
    }
}
