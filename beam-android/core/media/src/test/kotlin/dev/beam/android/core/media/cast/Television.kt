// Media3's own player skeleton is @UnstableApi, like the player it implements.
@file:UnstableApi

package dev.beam.android.core.media.cast

import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import dev.beam.android.core.testing.Fixtures
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import org.robolectric.Shadows.shadowOf
import uniffi.beam_client_core.MediaSourceView

/**
 * A television that does what it is told and is where the test puts it.
 *
 * As a Chromecast does, it says it is idle before it has begun, after it has
 * finished and once it has given up alike.
 */
internal class Television : SimpleBasePlayer(Looper.getMainLooper()) {
    /** Everything it was ever given to play, in order. */
    val given: MutableList<List<MediaItem>> = mutableListOf()

    private var items: List<MediaItem> = emptyList()
    private var index = 0
    private var positionMs = 0L
    private var isBegun = false
    private var isMeantToPlay = false
    private var speed = 1f

    /** It has fetched enough to play. */
    fun begin() = change { isBegun = true }

    /** It has played on to [positionMs] of the part at [index]. */
    fun reach(
        positionMs: Long,
        index: Int = this.index,
    ) = change {
        this.index = index
        this.positionMs = positionMs
    }

    /** It has nothing more to play: the end, or a file it could not go on fetching. */
    fun fallIdle() = change { isBegun = false }

    /** The grant in the link it is playing from. */
    fun grant(): String? =
        currentMediaItem
            ?.localConfiguration
            ?.uri
            ?.getQueryParameter("grant")

    private fun change(what: () -> Unit) {
        what()
        invalidateState()
    }

    private fun done(what: () -> Unit): ListenableFuture<*> {
        what()
        return Futures.immediateVoidFuture()
    }

    override fun getState(): State =
        State
            .Builder()
            .setAvailableCommands(
                Player.Commands
                    .Builder()
                    .addAllCommands()
                    .build(),
            ).setPlaylist(
                items.mapIndexed { at, item ->
                    MediaItemData
                        .Builder(at)
                        .setMediaItem(item)
                        .setDurationUs(Util.msToUs(PART_MS))
                        .build()
                },
            ).setCurrentMediaItemIndex(if (items.isEmpty()) C.INDEX_UNSET else index)
            .setContentPositionMs(positionMs)
            .setPlayWhenReady(isMeantToPlay, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(if (isBegun && items.isNotEmpty()) Player.STATE_READY else Player.STATE_IDLE)
            .setPlaybackParameters(PlaybackParameters(speed))
            .build()

    override fun handleSetMediaItems(
        mediaItems: List<MediaItem>,
        startIndex: Int,
        startPositionMs: Long,
    ) = done {
        given += mediaItems
        items = mediaItems
        index = startIndex
        positionMs = startPositionMs
        isBegun = false
    }

    override fun handleRemoveMediaItems(
        fromIndex: Int,
        toIndex: Int,
    ) = done { items = emptyList() }

    override fun handlePrepare() = done {}

    override fun handleStop() = done { isBegun = false }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean) = done { isMeantToPlay = playWhenReady }

    override fun handleSetPlaybackParameters(playbackParameters: PlaybackParameters) =
        done { speed = playbackParameters.speed }

    override fun handleSeek(
        mediaItemIndex: Int,
        positionMs: Long,
        seekCommand: Int,
    ) = done {
        index = mediaItemIndex
        this.positionMs = positionMs
    }

    internal companion object {
        /** How long it finds each file to be: `Fixtures.part`'s length. */
        const val PART_MS: Long = 3_000_000L
    }
}

/** Let everything due now happen: Media3 tells its listeners through the main looper. */
@OptIn(ExperimentalCoroutinesApi::class)
internal fun TestScope.settle() {
    runCurrent()
    shadowOf(Looper.getMainLooper()).idle()
    runCurrent()
}

/** A version every Chromecast plays. */
internal fun playable(fileId: String): MediaSourceView =
    Fixtures.source(
        fileId = fileId,
        container = "mov,mp4,m4a",
        videoCodec = "h264",
        width = 1920u,
        height = 1080u,
        audioTracks = listOf(Fixtures.audioTrack(codec = "aac")),
    )
