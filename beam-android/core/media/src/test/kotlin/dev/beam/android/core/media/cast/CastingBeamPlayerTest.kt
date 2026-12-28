// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.cast

import android.os.Looper
import androidx.media3.cast.DefaultMediaItemConverter
import androidx.media3.common.util.UnstableApi
import androidx.media3.test.utils.TestExoPlayerBuilder
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.media.player.DownloadCacheRule
import dev.beam.android.core.media.player.ExoBeamPlayer
import dev.beam.android.core.media.player.NeverSustained
import dev.beam.android.core.media.player.NoPlaybackSession
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.MediaSourceView

/**
 * The player as a television is connected and let go, over the app's real
 * player on this side and a [Television] on the other.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
class CastingBeamPlayerTest {
    private val context = RuntimeEnvironment.getApplication()
    private val exoPlayer = TestExoPlayerBuilder(context).build()
    private val playback = FakePlaybackRepository().apply { sourceList = listOf(playable("file-1")) }
    private val television = Television()
    private val connected = MutableStateFlow<CastReceiver?>(null)

    @get:Rule val downloads = DownloadCacheRule()

    @After
    fun tearDown() = exoPlayer.release()

    @Test
    fun `nothing a television is sent carries the session, only a grant to the one file`() =
        casting {
            // As it goes over the wire to the Chromecast, headers, artwork and
            // custom data included.
            val sent =
                television.given.flatten().joinToString {
                    DefaultMediaItemConverter().toMediaQueueItem(it).toJson().toString()
                }

            assertFalse(sent, "Cookie" in sent)
            assertFalse(sent, "beam_session" in sent)
            assertFalse("the artwork needs a session, so it stays here", ARTWORK in sent)
            assertTrue(sent, "grant=grant-1" in sent)
            assertEquals(listOf(FILE_ID), playback.grantRequests)
        }

    @Test
    fun `the television starts where the phone was, and the phone lets go`() =
        runTest {
            val player = player(backgroundScope)
            player.play(REQUEST)
            player.seekTo(600_000L)
            settle()

            connected.value = LIVING_ROOM
            settle()

            assertEquals(600_000L, television.currentPosition)
            assertTrue(television.playWhenReady)
            assertEquals("loaded in one place at a time", 0, exoPlayer.mediaItemCount)
            assertEquals("Living Room", player.state.value.castingTo)
        }

    @Test
    fun `a version the television cannot play is swapped for one it can, at the same moment`() =
        casting(sources = listOf(Fixtures.source(FILE_ID), playable("file-hd"))) { player ->
            assertEquals("file-hd", television.currentMediaItem?.mediaId)
            assertEquals(START_MS, television.currentPosition)
            assertEquals(
                "file-hd",
                player.state.value.request
                    ?.fileId,
            )
            assertEquals("no link to a file it is not sent", listOf("file-hd"), playback.grantRequests)
        }

    @Test
    fun `a title with no version it can play is refused, and stays on the phone`() =
        runTest {
            playback.sourceList = listOf(Fixtures.source(FILE_ID))
            val player = player(backgroundScope)
            player.play(REQUEST)

            connected.value = LIVING_ROOM
            settle()
            assertNotNull(player.state.value.error)
            assertTrue(television.given.isEmpty() && playback.grantRequests.isEmpty())

            connected.value = null
            settle()
            assertNull(player.state.value.error)
            assertEquals("still loaded, where it was", START_MS, exoPlayer.currentPosition)
        }

    @Test
    fun `progress goes on being reported from where the television is`() =
        casting { player ->
            television.reach(900_000L)
            settle()
            player.pause()
            settle()
            assertEquals(900.0, playback.reportedProgress.last().positionSecs, 0.0)
            assertEquals(FILE_ID, playback.reportedProgress.last().fileId)

            player.seekTo(1_200_000L)
            settle()
            assertEquals(1_200_000L, television.currentPosition)
            assertEquals(1_200.0, playback.reportedProgress.last().positionSecs, 0.0)
        }

    @Test
    fun `a link that is running out is replaced where the film is`() =
        casting { player ->
            television.reach(900_000L)
            settle()

            advanceTimeBy(RENEWAL_MS + 1)

            assertEquals(2, television.given.size)
            assertTrue(television.currentMediaItem?.url().orEmpty(), television.grant() == "grant-2")
            assertEquals(900_000L, television.currentPosition)
            assertTrue(television.playWhenReady)
            television.begin()
            assertNull(player.state.value.error)

            // And that one in its turn.
            advanceTimeBy(RENEWAL_MS + 1)
            assertEquals("grant-3", television.grant())
        }

    @Test
    fun `a link that cannot be replaced yet is asked for again, and the film plays on`() =
        casting { player ->
            playback.grantFailure = offline()
            advanceTimeBy(RENEWAL_MS + 1)
            assertEquals("still on the first", 1, television.given.size)
            assertTrue(player.state.value.isPlaying)

            playback.grantFailure = null
            advanceTimeBy(60_001)
            assertEquals(2, television.given.size)
        }

    @Test
    fun `each part of a film has a link of its own, and progress follows the part`() =
        runTest {
            playback.plans[FILE_ID] = Fixtures.plan(listOf(Fixtures.part(FILE_ID), Fixtures.part("file-1b")))
            val player = player(backgroundScope)
            player.play(REQUEST)
            connected.value = LIVING_ROOM
            settle()
            assertEquals(listOf(FILE_ID, "file-1b"), playback.grantRequests)

            television.begin()
            television.reach(60_000L, index = 1)
            settle()
            player.pause()
            settle()

            assertEquals(1, player.state.value.partIndex)
            assertEquals("file-1b", playback.reportedProgress.last().fileId)
            assertEquals(60.0, playback.reportedProgress.last().positionSecs, 0.0)
        }

    @Test
    fun `a film that plays out has ended`() =
        casting { player ->
            television.reach(Television.PART_MS - 1_000)
            settle()
            television.fallIdle()
            settle()

            assertTrue(player.state.value.hasEnded)
            assertNull(player.state.value.error)
            assertEquals(2_999.0, playback.reportedProgress.last().positionSecs, 0.0)
        }

    @Test
    fun `a television the server stops serving is not the end of the film`() =
        casting { player ->
            // What a disabled account looks like from here: the server answers
            // its next request with a 401, and it gives up.
            television.reach(900_000L)
            settle()
            television.fallIdle()
            settle()

            assertFalse(player.state.value.hasEnded)
            assertNotNull(player.state.value.error)
            assertEquals(900.0, playback.reportedProgress.last().positionSecs, 0.0)
        }

    @Test
    fun `letting the television go brings the film back paused, in the version the viewer chose`() =
        casting(sources = listOf(Fixtures.source(FILE_ID), playable("file-hd"))) { player ->
            television.reach(900_000L)
            settle()

            connected.value = null
            settle()

            assertNull(player.state.value.castingTo)
            assertEquals(FILE_ID, exoPlayer.currentMediaItem?.mediaId)
            assertEquals(900_000L, exoPlayer.currentPosition)
            assertFalse(exoPlayer.playWhenReady)
        }

    @Test
    fun `the next title goes to the television too, and closing the player stops it`() =
        casting { player ->
            playback.sourceList = listOf(playable("file-2"))
            player.play(REQUEST.copy(episodeId = "episode-2", fileId = "file-2", startPositionSecs = 0.0))
            assertEquals("file-2", television.currentMediaItem?.mediaId)
            assertEquals("the phone never loads it", 0, exoPlayer.mediaItemCount)

            player.stop()
            assertEquals(0, television.mediaItemCount)
            settle()
            assertEquals(PlaybackUiState(), player.state.value)
        }

    /** A film the television has taken over and begun. */
    private fun casting(
        sources: List<MediaSourceView> = playback.sourceList,
        body: suspend TestScope.(CastingBeamPlayer) -> Unit,
    ) = runTest {
        playback.sourceList = sources
        val player = player(backgroundScope)
        player.play(REQUEST)
        connected.value = LIVING_ROOM
        settle()
        television.begin()
        settle()
        body(player)
    }

    /** Let everything due now happen: Media3 tells its listeners through the main looper. */
    private fun TestScope.settle() {
        runCurrent()
        shadowOf(Looper.getMainLooper()).idle()
        runCurrent()
    }

    private fun player(scope: CoroutineScope) =
        CastingBeamPlayer(
            local =
                ExoBeamPlayer(
                    context = context,
                    exoPlayer = exoPlayer,
                    repository = playback,
                    telemetry = FakeTelemetryRepository(),
                    clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
                    downloadCache = downloads.cache,
                    completedDownloads = { null },
                    scope = scope,
                    sessions = NoPlaybackSession,
                    rebuffers = NeverSustained,
                ),
            receivers =
                object : CastReceivers {
                    override val connected = this@CastingBeamPlayerTest.connected
                },
            repository = playback,
            resources = context.resources,
            scope = scope,
            sessions = NoPlaybackSession,
            nowUnix = { 0L },
        )

    private fun Television.grant(): String? = currentMediaItem?.url()?.substringAfter("grant=")

    private fun androidx.media3.common.MediaItem.url(): String = localConfiguration?.uri.toString()

    private fun offline() = BeamException.Network("connection refused", retryable = true)

    private val LIVING_ROOM get() = CastReceiver(television, "Living Room")

    private companion object {
        const val FILE_ID = "file-1"
        const val ARTWORK = "https://beam.test/v1/artwork/poster"
        const val START_MS = 300_000L

        /** The fake's grants last four hours, and the core replaces one ten minutes early at the latest. */
        const val RENEWAL_MS = 12_600_000L

        val REQUEST =
            PlaybackRequest(
                mediaId = "media-1",
                fileId = FILE_ID,
                title = "Arrival",
                artworkUrl = ARTWORK,
                startPositionSecs = START_MS / 1_000.0,
            )

        /** What every Chromecast plays. */
        fun playable(fileId: String): MediaSourceView =
            Fixtures.source(
                fileId = fileId,
                container = "mov,mp4,m4a",
                videoCodec = "h264",
                width = 1920u,
                height = 1080u,
                audioTracks = listOf(Fixtures.audioTrack(codec = "aac")),
            )
    }
}
