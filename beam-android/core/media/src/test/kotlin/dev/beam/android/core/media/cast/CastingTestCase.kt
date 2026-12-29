// Media3's test players are @UnstableApi, like the ExoPlayer surface itself.
@file:UnstableApi

package dev.beam.android.core.media.cast

import androidx.media3.common.util.UnstableApi
import androidx.media3.test.utils.TestExoPlayerBuilder
import dev.beam.android.core.media.http.BeamHttpClientFactory
import dev.beam.android.core.media.player.DownloadCacheRule
import dev.beam.android.core.media.player.ExoBeamPlayer
import dev.beam.android.core.media.player.FilmLoadControl
import dev.beam.android.core.media.player.NeverSustained
import dev.beam.android.core.media.player.NoPlaybackSession
import dev.beam.android.core.media.player.Openings
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.FakeNetwork
import dev.beam.android.core.testing.FakePlaybackRepository
import dev.beam.android.core.testing.FakeTelemetryRepository
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Rule
import org.robolectric.RuntimeEnvironment
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.MediaSourceView

/**
 * The app's real player on this side, a [Television] on the other, and what
 * connects them.
 */
@OptIn(ExperimentalCoroutinesApi::class)
abstract class CastingTestCase internal constructor() {
    private val context = RuntimeEnvironment.getApplication()
    internal val exoPlayer = TestExoPlayerBuilder(context).build()
    internal val playback = FakePlaybackRepository().apply { sourceList = listOf(playable("file-1")) }
    internal val television = Television()
    internal val connected = MutableStateFlow<CastReceiver?>(null)

    @get:Rule val downloads = DownloadCacheRule()

    @After
    fun tearDown() = exoPlayer.release()

    /** A film the television has taken over and begun. */
    internal fun casting(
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

    internal fun player(scope: CoroutineScope) =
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
                    network = FakeNetwork(),
                    loadControl = FilmLoadControl(),
                    openings = Openings(downloads.openings),
                ),
            receivers =
                object : CastReceivers {
                    override val connected = this@CastingTestCase.connected
                },
            repository = playback,
            resources = context.resources,
            scope = scope,
            sessions = NoPlaybackSession,
            nowUnix = { 0L },
        )

    internal fun offline() = BeamException.Network("connection refused", retryable = true)

    internal val LIVING_ROOM get() = CastReceiver(television, "Living Room")

    internal companion object {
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

        val NEXT = REQUEST.copy(episodeId = "episode-2", fileId = "file-2", startPositionSecs = 0.0)
    }
}
