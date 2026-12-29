package dev.beam.android.feature.player

import dev.beam.android.core.media.player.BeamPlayer
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.testing.offlineFailure
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.beam_client_core.PlaybackPart
import uniffi.beam_client_core.SwitchTrigger

/**
 * A player that records what it was told to do.
 *
 * The reason the [BeamPlayer] interface exists: Robolectric can host an
 * ExoPlayer but cannot decode, so the behaviour worth asserting here -- what
 * happens when a title ends -- is only reachable through a fake that can be
 * driven straight to that state.
 */
internal class FakeBeamPlayer : BeamPlayer {
    private val mutableState = MutableStateFlow(PlaybackUiState())
    override val state: StateFlow<PlaybackUiState> = mutableState

    /** What [stats] answers. */
    var measured: PlaybackStats? = null

    override fun stats(): PlaybackStats? = measured

    /** Every request passed to [play], in order. */
    val played: MutableList<PlaybackRequest> = mutableListOf()

    /** Every file id passed to [switchSource]. */
    val switched: MutableList<String> = mutableListOf()

    /** Who chose each switch in [switched], in the same order. */
    val switchTriggers: MutableList<SwitchTrigger> = mutableListOf()

    /** Every seek delta, in milliseconds. */
    val seeks: MutableList<Long> = mutableListOf()

    /** Whether [stop] was called. */
    var stopped: Boolean = false
        private set

    /** Whether [release] was called. */
    var released: Boolean = false
        private set

    override suspend fun play(request: PlaybackRequest) {
        played += request
        mutableState.value = PlaybackUiState(request = request, isPlaying = true)
    }

    override fun resume() {
        mutableState.value = mutableState.value.copy(isPlaying = true)
    }

    override fun pause() {
        mutableState.value = mutableState.value.copy(isPlaying = false)
    }

    override fun seekTo(positionMs: Long) {
        seeks += positionMs
        mutableState.value = mutableState.value.copy(positionMs = positionMs)
    }

    override fun seekBy(deltaMs: Long) {
        seeks += deltaMs
    }

    override fun setSpeed(speed: Float) {
        mutableState.value = mutableState.value.copy(speed = speed)
    }

    override fun selectAudioTrack(id: String) = Unit

    override fun selectSubtitleTrack(id: String?) = Unit

    override suspend fun switchSource(
        fileId: String,
        trigger: SwitchTrigger,
    ) {
        switched += fileId
        switchTriggers += trigger
        // As the real player does: a different file starts with a clean
        // rebuffering verdict.
        mutableState.value =
            mutableState.value.copy(
                request = mutableState.value.request?.copy(fileId = fileId),
                isRebufferingSustained = false,
            )
    }

    override fun stop() {
        stopped = true
    }

    override fun release() {
        released = true
    }

    /** Drive the player to the core's verdict that the current file keeps stalling. */
    fun rebufferPersistently() {
        mutableState.value = mutableState.value.copy(isRebufferingSustained = true, isBuffering = true)
    }

    /** Give the current item its parts, as the player learns them from the core's plan. */
    fun load(
        parts: List<PlaybackPart>,
        durationMs: Long,
        partIndex: Int = 0,
    ) {
        mutableState.value =
            mutableState.value.copy(
                parts = parts,
                partCount = parts.size,
                partIndex = partIndex,
                durationMs = durationMs,
            )
    }

    /** Play on to [positionMs]. */
    fun reach(positionMs: Long) {
        mutableState.value = mutableState.value.copy(positionMs = positionMs)
    }

    /** Drive the player to the end of the current item. */
    fun finish() {
        mutableState.value = mutableState.value.copy(hasEnded = true, isPlaying = false)
    }

    /** Give the current item a length, as the player learns it from the file. */
    fun showDuration(durationMs: Long) {
        mutableState.value = mutableState.value.copy(durationMs = durationMs)
    }

    /** Stop the current item with a failure no other version would fix. */
    fun fail() {
        val failure = offlineFailure()
        mutableState.value =
            mutableState.value.copy(
                isPlaying = false,
                error = PlaybackFailure(message = failure.message, isRetryable = failure.retryable),
            )
    }
}
