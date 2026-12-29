// Media3's loading surface is @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import android.net.Uri
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.ParserException
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.source.LoadEventInfo
import androidx.media3.exoplayer.source.MediaLoadData
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import uniffi.beam_client_core.RecoveryMonitor
import uniffi.beam_client_core.StopCause
import java.io.IOException

/** What ExoPlayer is told to do about a failed read, by the core's own rule. */
@RunWith(RobolectricTestRunner::class)
class ReadRecoveryTest {
    private var nowMs = 100_000L
    private var changes = 0
    private val gaveUp = mutableListOf<StopCause>()
    private val recovery =
        ReadRecovery(
            RecoveryMonitor(),
            Looper.getMainLooper(),
            nowMs = { nowMs },
            listener =
                object : ReadRecovery.Listener {
                    override fun onReadsChanged() {
                        changes++
                    }

                    override fun onGaveUp(
                        cause: StopCause,
                        error: IOException,
                    ) {
                        gaveUp += cause
                    }
                },
        ).apply { begin(setOf(FILM)) }

    @Test
    fun `a refusal and a missing file stop at once, however much is buffered`() {
        for ((status, cause) in listOf(401 to StopCause.REFUSED, 403 to StopCause.REFUSED, 404 to StopCause.MISSING)) {
            recovery.begin(setOf(FILM))
            recovery.publishBuffered(30_000L, isPlaying = true)

            assertEquals("$status", C.TIME_UNSET, fail(answered(status)))

            assertEquals("$status", cause, recovery.stopped)
            assertFalse(recovery.isRetrying)
        }
        assertEquals(listOf(StopCause.REFUSED, StopCause.REFUSED, StopCause.MISSING), gaveUp)
        assertEquals("nothing was tried again", 0, recovery.retries)
    }

    @Test
    fun `a lost connection is tried again quietly while there is film left`() {
        recovery.publishBuffered(30_000L, isPlaying = true)

        assertTrue("tried again", fail(lost()) != C.TIME_UNSET)

        assertTrue(recovery.isRetrying)
        assertFalse(recovery.isVisible)
        assertEquals(1, recovery.retries)
    }

    @Test
    fun `film played since the buffer was last read is not counted as left`() {
        recovery.publishBuffered(3_000L, isPlaying = true)
        nowMs += 3_000L
        fail(lost())
        assertTrue("it has run out by now", recovery.isVisible)

        recovery.publishBuffered(3_000L, isPlaying = false)
        nowMs += 3_000L
        fail(lost())
        assertFalse("a paused film uses none", recovery.isVisible)
    }

    @Test
    fun `a server that stays away long enough ends it, and says which it was`() {
        for ((error, cause) in listOf(lost() to StopCause.UNREACHABLE, answered(503) to StopCause.SERVER_ERROR)) {
            recovery.begin(setOf(FILM))
            recovery.publishBuffered(0L, isPlaying = false)
            var attempts = 0
            while (true) {
                val delayMs = fail(error)
                if (delayMs == C.TIME_UNSET) break
                nowMs += delayMs
                attempts++
            }
            assertTrue("$cause: tried first", attempts > 1)
            assertEquals(cause, recovery.stopped)
        }
    }

    @Test
    fun `bytes of the film end the recovery, and bytes of anything else do not`() {
        fail(lost())
        recovery.onRead(SUBTITLE)
        assertTrue(recovery.isRetrying)

        recovery.onRead(FILM)
        idle()

        assertFalse(recovery.isRetrying)
        assertFalse(recovery.isVisible)
        assertEquals("told of the failure and of its end", 2, changes)
    }

    @Test
    fun `a subtitle file or a film that cannot be read are not the connection's failures`() {
        assertTrue("ExoPlayer's own rule tries again", fail(answered(404), SUBTITLE) != C.TIME_UNSET)
        assertEquals("and gives up", C.TIME_UNSET, fail(answered(404), SUBTITLE, errorCount = 4))
        assertEquals(C.TIME_UNSET, fail(ParserException.createForMalformedContainer("broken", null)))

        assertFalse(recovery.isRetrying)
        assertNull(recovery.stopped)
        assertEquals(0, changes)
    }

    @Test
    fun `what the last film's reads ran into says nothing of the next`() {
        val delayMs = recovery.getRetryDelayMsFor(info(lost(), FILM, 1))
        assertTrue(delayMs != C.TIME_UNSET)

        recovery.begin(setOf("https://beam.test/v1/files/file-2/stream"))
        idle()

        assertFalse(recovery.isRetrying)
        assertEquals("the film it was about is gone", 0, changes)
    }

    private fun fail(
        error: IOException,
        url: String = FILM,
        errorCount: Int = 1,
    ): Long = recovery.getRetryDelayMsFor(info(error, url, errorCount)).also { idle() }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun info(
        error: IOException,
        url: String,
        errorCount: Int,
    ) = LoadErrorHandlingPolicy.LoadErrorInfo(
        LoadEventInfo.Builder(1L, spec(url), nowMs).build(),
        MediaLoadData(C.DATA_TYPE_MEDIA),
        error,
        errorCount,
    )

    private fun lost() =
        HttpDataSource.HttpDataSourceException(
            IOException("connection reset"),
            spec(FILM),
            PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED,
            HttpDataSource.HttpDataSourceException.TYPE_READ,
        )

    private fun answered(status: Int) =
        HttpDataSource.InvalidResponseCodeException(status, null, null, emptyMap(), spec(FILM), ByteArray(0))

    private fun spec(url: String) = DataSpec(Uri.parse(url))

    private companion object {
        const val FILM = "https://beam.test/v1/files/file-1/stream"
        const val SUBTITLE = "https://beam.test/v1/files/file-1/subtitles/s1"
    }
}
