// Media3's test players and offline surface are @UnstableApi, like ExoPlayer itself.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.offline.Download
import androidx.media3.test.utils.TestExoPlayerBuilder
import androidx.media3.test.utils.robolectric.TestPlayerRunHelper
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.media.download.DownloadRepositoryHarness
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.GraphicsMode
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.PlaybackPlan

/**
 * A film in two parts, the second with subtitle files beside it, downloaded
 * by the real manager and played by a real ExoPlayer on the real core's plan,
 * once its server is out of reach.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class OfflineFilmTest : DownloadRepositoryHarness() {
    @get:Rule val rooms = DownloadCacheRule()

    /** With the renderers the app's player has, since the test player's own draw no subtitles. */
    private val exoPlayer: ExoPlayer =
        TestExoPlayerBuilder(RuntimeEnvironment.getApplication())
            .setRenderersFactory(DefaultRenderersFactory(RuntimeEnvironment.getApplication()))
            // The player's clock runs on while the second part is being opened, which it does not
            // see, and can pass the ten seconds without progress that Media3 stops playback after.
            .setStuckPlayingDetectionTimeoutMs(Int.MAX_VALUE)
            .build()

    @After
    fun releasePlayer() = exoPlayer.release()

    @Test
    fun `with no connection both parts play in order with the downloaded subtitles`() =
        runTest {
            downloadFilm()
            goOffline()

            playToTheEnd()
        }

    @Test
    fun `with the session expired both parts play in order with the downloaded subtitles`() =
        runTest {
            downloadFilm()
            // The server refuses the next request, which withdraws the session.
            canned.clear()
            core.playbackPlan(FILM, CD1)
            val refused = runCatching { core.playbackPlan(FILM, CD1) }.exceptionOrNull()
            assertEquals(BeamException.Unauthenticated::class, refused?.let { it::class })

            playToTheEnd()
        }

    @Test
    fun `while a part is not downloaded, a signed-out viewer plays the part that is`() =
        runTest {
            downloadFilm()
            repository.manager().removeDownload(CD2)
            awaitUntil { indexed().none { it.request.id == CD2 } }
            core.logout(serverId(HOME))

            val player = play()

            assertNull(player.state.value.error)
            assertEquals(listOf(CD1), queued())
            player.stop()
        }

    @Test
    fun `a subtitle file that is not downloaded is left out, and both parts still play signed out`() =
        runTest {
            downloadFilm()
            repository.manager().removeDownload(SUBRIP)
            awaitUntil { indexed().none { it.request.id == SUBRIP } }
            core.logout(serverId(HOME))
            val asked = synchronized(cookies) { cookies.size }

            val player = play()
            val played = playedParts()

            assertEquals(listOf(CD1, CD2), queued())
            assertEquals(
                "nothing could fetch it",
                emptyList<MediaItem.SubtitleConfiguration>(),
                exoPlayer.getMediaItemAt(1).localConfiguration?.subtitleConfigurations,
            )
            TestPlayerRunHelper.run(exoPlayer).untilState(Player.STATE_ENDED)

            assertNull(player.state.value.error)
            assertEquals(listOf(CD1, CD2), played)
            assertEquals(
                "only the downloaded file, which cannot be drawn",
                listOf(false),
                player.state.value.subtitleTracks
                    .map { it.isSupported },
            )
            assertEquals("every byte came from the cache", asked, synchronized(cookies) { cookies.size })
            player.stop()
        }

    /** Download every item of the film while the server is there and the viewer signed in. */
    private suspend fun downloadFilm() {
        canned["/v1/me"] = ME
        canned["/v1/media/$FILM/sources"] = SOURCES
        bytes["/v1/files/$CD1/download"] = OfflinePlaybackTest.WAV
        bytes["/v1/files/$CD2/download"] = OfflinePlaybackTest.WAV
        bytes["/v1/files/$CD2/subtitles/$SUBRIP"] = "1\n00:00:00,000 --> 00:00:01,000\nHarry Lime\n".toByteArray()
        core.completeLogin(serverId(HOME), "opaque-session")
        sessions[serverId(HOME)] = config(FRESH)
        enqueue(CD1, on = HOME, mediaId = FILM)
        awaitUntil { indexed().count { it.state == Download.STATE_COMPLETED } == 4 }
    }

    private suspend fun play(): ExoBeamPlayer {
        // On a clock of its own: `runTest` runs its clock until nothing is
        // left to do, which for a player a failed assertion left going, and
        // still polling its position, is never. Named, because a scope takes
        // the main dispatcher's clock otherwise, which is `runTest`'s.
        val scope = TestScope(TestCoroutineScheduler())
        val player =
            ExoBeamPlayer(
                context = RuntimeEnvironment.getApplication(),
                exoPlayer = exoPlayer,
                repository = corePlans(),
                telemetry = FakeTelemetryRepository(),
                clients = BeamHttpClientFactory(BeamHttpClientFactory.shared()),
                downloadCache = cache,
                completedDownloads = repository,
                scope = scope,
                sessions = NoPlaybackSession,
                rebuffers = NeverSustained,
                network = FakeNetwork(),
                loadControl = FilmLoadControl(),
                openings = Openings(rooms.openings),
            )
        player.play(PlaybackRequest(mediaId = FILM, fileId = CD1, title = "The Third Man", durationSecs = 2.0))
        scope.runCurrent()
        return player
    }

    private suspend fun playToTheEnd() {
        val asked = synchronized(cookies) { cookies.size }
        val player = play()
        val played = playedParts()
        val drawn = mutableListOf<String>()
        exoPlayer.addListener(
            object : Player.Listener {
                override fun onEvents(
                    source: Player,
                    events: Player.Events,
                ) {
                    source.currentCues.cues.forEach { drawn += "${it.text}" }
                }
            },
        )

        assertEquals(listOf(CD1, CD2), queued())
        TestPlayerRunHelper.run(exoPlayer).untilState(Player.STATE_READY)
        assertEquals("the first part has none", emptyList<TrackOption>(), player.state.value.subtitleTracks)
        awaitUntil { player.state.value.partIndex == 1 }
        // Held at its start: the part is a second long, and could end before
        // its subtitle file has been read.
        player.pause()
        player.seekTo(0L)
        awaitUntil { player.state.value.subtitleTracks.size == 2 }
        val (subRip, pictures) = player.state.value.subtitleTracks
        assertEquals(listOf(true, false), listOf(subRip, pictures).map { it.isSupported })

        player.selectSubtitleTrack(subRip.id)
        TestPlayerRunHelper.run(exoPlayer).untilPendingCommandsAreFullyHandled()
        TestPlayerRunHelper.run(exoPlayer).untilFullyBuffered()
        player.resume()
        TestPlayerRunHelper.run(exoPlayer).untilState(Player.STATE_ENDED)

        assertNull(player.state.value.error)
        assertEquals(listOf(CD1, CD2), played)
        assertEquals(setOf("Harry Lime"), drawn.toSet())
        assertEquals("every byte came from the cache", asked, synchronized(cookies) { cookies.size })
        player.stop()
    }

    /** The parts the player goes through from here, in order, as it reaches each. */
    private fun playedParts(): List<String> {
        val played = mutableListOf<String>()
        exoPlayer.addListener(
            object : Player.Listener {
                override fun onEvents(
                    source: Player,
                    events: Player.Events,
                ) {
                    source.currentMediaItem?.mediaId?.let { if (it != played.lastOrNull()) played += it }
                }
            },
        )
        return played
    }

    private fun queued() = (0 until exoPlayer.mediaItemCount).map { exoPlayer.getMediaItemAt(it).mediaId }

    /** The core's own plans, and a fake for everything else a player asks for. */
    private fun corePlans(): PlaybackRepository =
        object : PlaybackRepository by FakePlaybackRepository() {
            override suspend fun playbackPlan(
                titleId: String?,
                fileId: String,
            ): PlaybackPlan = core.playbackPlan(titleId, fileId)

            override suspend fun downloadedPlaybackPlan(fileId: String): PlaybackPlan? =
                core.downloadedPlaybackPlan(fileId)
        }

    private companion object {
        const val FILM = "a0a0a0a0-0000-4000-8000-000000000001"
        const val CD1 = "c1c1c1c1-0000-4000-8000-000000000001"
        const val CD2 = "c2c2c2c2-0000-4000-8000-000000000002"
        const val SUBRIP = "5d5d5d5d-0000-4000-8000-000000000002"
        const val PICTURES = "5e5e5e5e-0000-4000-8000-000000000002"

        const val ME = """{"id":"00000000-0000-0000-0000-0000000000a1","display_name":"Ada","is_admin":false}"""

        private fun part(
            id: String,
            number: Int,
            subtitles: String = "",
        ) = """{"file_id":"$id","part_number":$number,"size_bytes":16044,"duration_secs":1.0,
                "subtitle_tracks":[$subtitles],
                "stream_url":"/v1/files/$id/stream","download_url":"/v1/files/$id/download"}"""

        private fun sidecar(
            id: String,
            codec: String,
        ) = """{"origin":"sidecar","index":null,"sidecar_id":"$id","codec":"$codec","language":"eng","title":null,
                "is_default":false,"is_forced":false,"is_hearing_impaired":false,"is_text":true,
                "url":"/v1/files/$CD2/subtitles/$id","webvtt_url":null}"""

        /** The film's one source; ExoPlayer draws the first of its subtitle files and not the second. */
        val SOURCES =
            """
            {"items":[
              {"file_id":"$CD1","is_primary":true,"edition":null,"episode_span":null,
               "parts":[${part(CD1, 1)},
                        ${part(CD2, 2, sidecar(SUBRIP, "subrip") + "," + sidecar(PICTURES, "hdmv_pgs_subtitle"))}],
               "size_bytes":32088,"mime_type":null,"container_format":"wav","duration_secs":2.0,
               "video_tracks":[],"audio_tracks":[],"subtitle_tracks":[],
               "stream_url":"/v1/files/$CD1/stream","download_url":"/v1/files/$CD1/download"}],
             "page_info":{"has_next_page":false,"has_previous_page":false,
                          "start_cursor":null,"end_cursor":null}}
            """.trimIndent()
    }
}
