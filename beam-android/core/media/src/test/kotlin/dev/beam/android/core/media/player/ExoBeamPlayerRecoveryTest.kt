// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.test.utils.TestExoPlayerBuilder
import androidx.media3.test.utils.robolectric.RobolectricUtil.runMainLooperUntil
import androidx.media3.test.utils.robolectric.TestPlayerRunHelper.advance
import dev.beam.android.core.media.R
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.uiText
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import mockwebserver3.SocketEffect
import okio.Buffer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.StopCause
import uniffi.beam_client_core.preloadOpeningBytes
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CopyOnWriteArrayList

/** A server that goes away and comes back, seen by the real player over a real connection. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class ExoBeamPlayerRecoveryTest {
    @get:Rule val rooms = DownloadCacheRule()

    private val exoPlayer: ExoPlayer = TestExoPlayerBuilder(RuntimeEnvironment.getApplication()).build()
    private val playback = FakePlaybackRepository()
    private val telemetry = FakeTelemetryRepository()
    private val network = FakeNetwork()
    private val server = MockWebServer()

    // On a clock of its own, as the player polls its position for good.
    private val scope = TestScope(TestCoroutineScheduler())

    /** What the server does with the next request; the default sends what was asked for. */
    @Volatile
    private var answer: (RecordedRequest) -> MockResponse = ::film

    /** The first byte each request asked for. */
    private val askedFrom = CopyOnWriteArrayList<Int>()

    @Before
    fun setUp() {
        server.dispatcher =
            object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    askedFrom += request.from()
                    return answer(request)
                }
            }
        server.start()
        playback.plans[FILE_ID] = planOf(FILE_ID)
    }

    @After
    fun tearDown() {
        exoPlayer.release()
        server.close()
    }

    private val player by lazy {
        ExoBeamPlayer(
            context = RuntimeEnvironment.getApplication(),
            exoPlayer = exoPlayer,
            repository = playback,
            telemetry = telemetry,
            clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
            downloadCache = rooms.cache,
            completedDownloads = { null },
            scope = scope,
            sessions = NoPlaybackSession,
            network = network,
            loadControl = FilmLoadControl(),
            openings = Openings(rooms.openings),
        )
    }

    @Test
    fun `a connection that drops mid-film is taken up again where it was as the network returns`() =
        runTest {
            answer = ::cutShort
            player.play(REQUEST)
            scope.runCurrent()
            playUntil(Player.STATE_READY)
            answer = { MockResponse.Builder().code(503).build() }
            network.network.value = null
            scope.runCurrent()

            // It plays what it has, and then waits.
            playUntil(Player.STATE_BUFFERING)
            val droppedAtMs = exoPlayer.currentPosition
            assertTrue("part of the film had come", droppedAtMs > 1_000L)
            assertEquals(PlaybackInterruption.Reconnecting, player.state.value.interruption)
            assertTrue(player.state.value.isStruggling)
            assertNull("playback has not given up", player.state.value.error)

            answer = ::film
            askedFrom.clear()
            network.network.value = FakeNetwork.WIFI
            scope.runCurrent()
            playUntil(Player.STATE_READY)

            assertTrue("the place is kept", exoPlayer.currentPosition >= droppedAtMs)
            assertTrue("and what was played is not read again", askedFrom.last() > 0)
            runMainLooperUntil { player.state.value.interruption == null }
            playUntil(Player.STATE_ENDED)
            val history = player.history()
            assertTrue("the report counts the attempts", history.retries > 0)
            assertNull(history.stopped)
            player.stop()
        }

    @Test
    fun `a refused session stops playback at once, though there is film left`() =
        runTest {
            answer = { if (askedFrom.size == 1) cutShort(it) else MockResponse.Builder().code(401).build() }
            player.play(REQUEST)
            scope.runCurrent()

            runMainLooperUntil { player.state.value.error != null }

            assertEquals(StopCause.REFUSED, player.history().stopped)
            assertEquals("asked for, refused, and not asked again", 2, askedFrom.size)
            assertEquals(Player.STATE_IDLE, exoPlayer.playbackState)
            player.stop()
        }

    @Test
    fun `trying again after a failure goes on from the same place`() =
        runTest {
            answer = { MockResponse.Builder().code(404).build() }
            player.play(REQUEST.copy(startPositionSecs = 20.0))
            scope.runCurrent()
            runMainLooperUntil { player.state.value.error != null }
            assertEquals(
                uiText(R.string.media_playback_missing),
                player.state.value.error!!
                    .message,
            )

            answer = ::film
            player.retry()
            playUntil(Player.STATE_READY)

            assertNull(player.state.value.error)
            assertTrue(exoPlayer.currentPosition >= 20_000L)
            assertNull(player.history().stopped)
            player.stop()
        }

    @Test
    fun `an episode made ready starts from what was read of it, and reports nothing until then`() =
        runTest {
            playback.plans[NEXT_ID] = planOf(NEXT_ID)

            player.readOpening("episode-2", NEXT_ID)

            assertEquals(1, askedFrom.size)
            assertTrue(telemetry.allEvents.isEmpty())
            assertTrue(playback.reportedProgress.isEmpty())
            assertNull(player.state.value.request)
            assertTrue("downloads are not where it goes", rooms.cache.keys.isEmpty())

            askedFrom.clear()
            answer = { error("the whole of this short film was read") }
            player.play(REQUEST.copy(fileId = NEXT_ID))
            scope.runCurrent()
            playUntil(Player.STATE_READY)
            assertEquals(emptyList<Int>(), askedFrom)
            player.stop()
        }

    @Test
    fun `no more than its opening is read of a long file, and its length is kept`() =
        runTest {
            val opening = preloadOpeningBytes().toInt()
            val whole = opening * 3
            answer = { MockResponse.Builder().body(Buffer().write(ByteArray(whole))).build() }
            playback.plans[NEXT_ID] = planOf(NEXT_ID)

            player.readOpening("episode-2", NEXT_ID)

            val key =
                Openings.keyOf(
                    playback.plans
                        .getValue(NEXT_ID)
                        .parts
                        .single(),
                )
            assertNotNull(rooms.openings.getCachedSpans(key).firstOrNull())
            assertEquals(opening.toLong(), rooms.openings.getCachedBytes(key, 0L, whole.toLong()))
            assertEquals(
                whole.toLong(),
                androidx.media3.datasource.cache.ContentMetadata
                    .getContentLength(rooms.openings.getContentMetadata(key)),
            )
            // Asked for again, it is here.
            player.readOpening("episode-2", NEXT_ID)
            assertEquals(1, askedFrom.size)
        }

    @Test
    fun `a file replaced since its opening was read plays from its own beginning`() =
        runTest {
            playback.plans[NEXT_ID] = planOf(NEXT_ID, sizeBytes = 1uL)
            player.readOpening("episode-2", NEXT_ID)
            askedFrom.clear()

            playback.plans[NEXT_ID] = planOf(NEXT_ID, sizeBytes = 2uL)
            player.play(REQUEST.copy(fileId = NEXT_ID))
            scope.runCurrent()
            playUntil(Player.STATE_READY)

            assertEquals(0, askedFrom.first())
            player.stop()
        }

    /** A failed read is no failure here until the player itself says so. */
    private fun playUntil(state: Int) = advance(exoPlayer).ignoringNonFatalErrors().untilState(state)

    private fun planOf(
        fileId: String,
        sizeBytes: ULong = FILM.size.toULong(),
    ) = Fixtures.plan(listOf(Fixtures.part(fileId, sizeBytes = sizeBytes).copy(url = urlOf(fileId))))

    private fun urlOf(fileId: String) = server.url("/v1/files/$fileId/stream").toString()

    private fun RecordedRequest.from(): Int =
        headers["Range"]?.removePrefix("bytes=")?.substringBefore('-')?.toInt() ?: 0

    private fun film(request: RecordedRequest): MockResponse {
        val from = request.from()
        return MockResponse
            .Builder()
            .code(if (from == 0) 200 else 206)
            .body(Buffer().write(FILM, from, FILM.size - from))
            .apply { if (from > 0) addHeader("Content-Range", "bytes $from-${FILM.size - 1}/${FILM.size}") }
            .build()
    }

    /** The film, with the connection lost half-way through sending it. */
    private fun cutShort(request: RecordedRequest): MockResponse =
        film(request).newBuilder().onResponseBody(SocketEffect.CloseSocket()).build()

    private companion object {
        const val FILE_ID = "file-1"
        const val NEXT_ID = "file-2"
        const val SECONDS = 60
        val REQUEST =
            PlaybackRequest(mediaId = "movie-1", fileId = FILE_ID, title = "Le Samourai", durationSecs = 60.0)

        /** A minute of 16-bit mono silence at 8 kHz, as a WAV file. */
        val FILM: ByteArray =
            run {
                val data = 8_000 * 2 * SECONDS
                val wav = OfflinePlaybackTest.WAV.copyOf(44 + data)
                ByteBuffer
                    .wrap(wav)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(4, 36 + data)
                    .putInt(40, data)
                wav
            }
    }
}
