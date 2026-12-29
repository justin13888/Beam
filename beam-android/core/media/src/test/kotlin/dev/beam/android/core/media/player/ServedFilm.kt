// Media3's load control is @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.source.TrackGroupArray
import androidx.media3.exoplayer.trackselection.ExoTrackSelection
import mockwebserver3.MockResponse
import mockwebserver3.MockResponseBody
import mockwebserver3.RecordedRequest
import mockwebserver3.SocketEffect
import okio.Buffer
import okio.BufferedSink
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CountDownLatch

/** A minute-long film, and the ways a server sends it. */
internal class ServedFilm {
    /** Opened once the player has gone to its place in the file it has just opened. */
    @Volatile
    private var inPlace = CountDownLatch(0)

    /** For the player [heldAfterOpening] is sent to. */
    val loadControl: LoadControl =
        object : DefaultLoadControl() {
            // Media3 calls this straight after the seek to the place playback starts from.
            override fun onTracksSelected(
                parameters: LoadControl.Parameters,
                trackGroups: TrackGroupArray,
                trackSelections: Array<out ExoTrackSelection?>,
            ) {
                super.onTracksSelected(parameters, trackGroups, trackSelections)
                letGo()
            }
        }

    /** Send whatever is held. */
    fun letGo() = inPlace.countDown()

    fun whole(request: RecordedRequest): MockResponse {
        val from = request.from()
        return MockResponse
            .Builder()
            .code(if (from == 0) 200 else 206)
            .body(Buffer().write(BYTES, from, BYTES.size - from))
            .apply { if (from > 0) addHeader("Content-Range", "bytes $from-${BYTES.size - 1}/${BYTES.size}") }
            .build()
    }

    /** The film, with the connection lost half-way through sending it. */
    fun cutShort(request: RecordedRequest): MockResponse =
        whole(request).newBuilder().onResponseBody(SocketEffect.CloseSocket()).build()

    /**
     * The film, of which no more than the opening is sent until the player has gone to its place.
     *
     * A file is opened by reading it from its start, and the player goes to its place once it knows
     * the format. Sent whole, the film could be read past that place first, and never asked for again.
     */
    fun heldAfterOpening(request: RecordedRequest): MockResponse {
        if (request.from() > 0) return whole(request)
        val opened = CountDownLatch(1)
        inPlace = opened
        val body =
            object : MockResponseBody {
                override val contentLength = BYTES.size.toLong()

                override fun writeTo(sink: BufferedSink) {
                    val opening = byteAt(OPENING_MS)
                    sink.write(BYTES, 0, opening)
                    sink.flush()
                    opened.await()
                    // A read under way ends only as bytes arrive, and the next request waits for it.
                    sink.write(BYTES, opening, BYTES.size - opening)
                }
            }
        return MockResponse.Builder().body(body).build()
    }

    companion object {
        private const val SECONDS = 60
        private const val HEADER_BYTES = 44
        private const val BYTES_PER_MS = 8 * 2

        /** How much [heldAfterOpening] sends at first. */
        const val OPENING_MS = 1_000L

        /** A minute of 16-bit mono silence at 8 kHz, as a WAV file. */
        val BYTES: ByteArray =
            run {
                val data = 1_000 * BYTES_PER_MS * SECONDS
                val wav = OfflinePlaybackTest.WAV.copyOf(HEADER_BYTES + data)
                ByteBuffer
                    .wrap(wav)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(4, 36 + data)
                    .putInt(40, data)
                wav
            }

        /** Where in [BYTES] the sample at [positionMs] is. */
        fun byteAt(positionMs: Long): Int = HEADER_BYTES + (positionMs * BYTES_PER_MS).toInt()
    }
}

/** The first byte asked for. */
internal fun RecordedRequest.from(): Int = headers["Range"]?.removePrefix("bytes=")?.substringBefore('-')?.toInt() ?: 0
