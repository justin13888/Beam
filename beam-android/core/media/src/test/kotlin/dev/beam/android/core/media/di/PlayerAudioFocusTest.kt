@file:UnstableApi

package dev.beam.android.core.media.di

import android.app.Application
import android.media.AudioAttributes
import android.media.AudioManager
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.test.utils.robolectric.RobolectricUtil.runMainLooperUntil
import androidx.test.core.app.ApplicationProvider
import dev.beam.android.core.media.player.FilmLoadControl
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The player the app builds, with no service anywhere. */
@RunWith(RobolectricTestRunner::class)
@Config(application = Application::class)
class PlayerAudioFocusTest {
    @Test
    fun `the first play takes audio focus as a film without the service`() {
        val application: Application = ApplicationProvider.getApplicationContext()
        val player = MediaModule.exoPlayer(application, FilmLoadControl())
        try {
            player.setMediaItem(MediaItem.fromUri("https://beam.test/film.mkv"))
            player.prepare()
            player.play()
            val audio = shadowOf(application.getSystemService(AudioManager::class.java))
            runMainLooperUntil { audio.lastAudioFocusRequest != null }

            val request = audio.lastAudioFocusRequest.audioFocusRequest
            assertNotNull(request)
            assertEquals(AudioManager.AUDIOFOCUS_GAIN, request.focusGain)
            assertEquals(AudioAttributes.CONTENT_TYPE_MOVIE, request.audioAttributes.contentType)
            assertEquals(AudioAttributes.USAGE_MEDIA, request.audioAttributes.usage)
        } finally {
            player.release()
        }
    }
}
