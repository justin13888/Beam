package dev.beam.android.core.media.cast

import androidx.media3.common.C
import androidx.media3.common.Player
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.media.R
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackPosition
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.player.ProgressReporter
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.beam_client_core.PlaybackPart

/** Knows what the television is doing, and tells the server how far it has got. */
internal class CastFollower(
    repository: PlaybackRepository,
    private val scope: CoroutineScope,
    /** Told that the television is no longer followed, for whatever reason. */
    private val onStopped: () -> Unit,
) : Player.Listener {
    private val mutableState = MutableStateFlow<PlaybackUiState?>(null)

    /** What the television is doing; null while it has nothing of ours. */
    val state: StateFlow<PlaybackUiState?> = mutableState

    private val reporter = ProgressReporter(repository, scope)
    private var ticker: Job? = null

    /**
     * Whether the television has begun what it was last given. Until then an
     * idle one is one that has not got to it, not one that has stopped.
     */
    private var hasBegun = false

    /** What the television is about to play, or null for nothing. Without parts, those are still being fetched. */
    fun expect(playback: PlaybackUiState?) {
        mutableState.value = playback
    }

    /** The television has been given new links, and has yet to begin them. */
    fun onLoading() {
        hasBegun = false
    }

    fun start(player: Player) {
        ticker =
            scope.launch {
                while (isActive) {
                    follow(player)
                    delay(POSITION_POLL_MS)
                }
            }
    }

    fun stop() {
        ticker?.cancel()
        onStopped()
        reporter.stop()
        report()
    }

    fun fail(failure: PlaybackFailure) {
        mutableState.update { it?.copy(error = failure, isPlaying = false, isBuffering = false) }
    }

    override fun onEvents(
        player: Player,
        events: Player.Events,
    ): Unit = follow(player)

    /** Take the television's word for where it is. */
    fun follow(player: Player) {
        val before = state.value ?: return
        if (before.parts.isEmpty() || before.error != null || before.hasEnded) return
        val playback = player.playbackState
        if (playback == Player.STATE_IDLE || playback == Player.STATE_ENDED) {
            if (hasBegun) finish(before)
            return
        }
        val index = before.parts.indexOfFirst { it.fileId == player.currentMediaItem?.mediaId }
        // Still on the title before this one: where it is says nothing here.
        if (index < 0) return
        hasBegun = true
        // From here progress is the new part's, which is what the server records.
        if (index != before.partIndex) reporter.stop()
        mutableState.value =
            before.copy(
                isPlaying = player.isPlaying,
                isBuffering = playback == Player.STATE_BUFFERING,
                partIndex = index,
                positionMs = player.currentPosition.coerceAtLeast(0L),
                durationMs = player.duration.takeIf { it != C.TIME_UNSET } ?: before.parts[index].durationMs(),
                speed = player.playbackParameters.speed,
            )
        if (player.playWhenReady == reporter.isRunning) return
        if (player.playWhenReady) {
            reporter.start(before.parts[index].fileId, ::sample)
        } else {
            reporter.stop()
            report()
        }
    }

    /** Send the position now. Nothing to send before the television has begun, or once it has ended. */
    fun report() {
        val playing = state.value ?: return
        if (!hasBegun || playing.hasEnded) return
        val fileId = playing.part?.fileId ?: return
        sample()?.let { reporter.forceReport(fileId, it) }
    }

    /**
     * The television has nothing more to play. Cast says the same for a title
     * that finished and one it gave up on, so where it had got to decides.
     */
    private fun finish(before: PlaybackUiState) {
        val hasEnded =
            before.partIndex == before.parts.lastIndex &&
                before.durationMs > 0L &&
                before.positionMs >= before.durationMs - END_MARGIN_MS
        stop()
        if (hasEnded) {
            mutableState.value = before.copy(isPlaying = false, isBuffering = false, hasEnded = true)
        } else {
            fail(
                PlaybackFailure(
                    uiText(R.string.media_cast_stopped, before.castingTo.orEmpty()),
                    isRetryable = false,
                ),
            )
        }
    }

    private fun sample(): PlaybackPosition? =
        state.value?.let { PlaybackPosition(it.positionMs, it.durationMs.takeIf { known -> known > 0L }) }

    private companion object {
        const val POSITION_POLL_MS = 500L

        /** A receiver stops a moment short of a file's stated length. */
        const val END_MARGIN_MS = 5_000L
    }
}

internal fun PlaybackPart.durationMs(): Long =
    durationSecs?.let { (it * MILLIS_PER_SECOND).toLong() } ?: PlaybackUiState.UNKNOWN_DURATION
