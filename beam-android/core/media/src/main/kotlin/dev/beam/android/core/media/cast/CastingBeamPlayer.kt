package dev.beam.android.core.media.cast

import android.content.res.Resources
import androidx.media3.common.C
import androidx.media3.common.Player
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.R
import dev.beam.android.core.media.player.BeamPlayer
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackPosition
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.player.ProgressReporter
import dev.beam.android.core.media.player.asPlaybackFailure
import dev.beam.android.core.media.session.PlaybackSessionConnector
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.beam_client_core.BeamException
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.grantRenewalDelaySecs
import uniffi.beam_client_core.partAbsoluteMs

/**
 * The app's player, on whichever screen the viewer is watching.
 *
 * With no television connected it is [local] and nothing else. While one is,
 * the television fetches the file itself with a media grant (ADR-0022), and
 * this drives it, reports its position to the server and replaces the grant
 * before it expires. The two never play at once: [local] is stopped once the
 * television has the title, and gets it back, paused, when it is let go.
 *
 * Main thread only, like both players.
 */
internal class CastingBeamPlayer(
    private val local: BeamPlayer,
    receivers: CastReceivers,
    private val repository: PlaybackRepository,
    private val resources: Resources,
    private val scope: CoroutineScope,
    private val sessions: PlaybackSessionConnector,
    private val nowUnix: () -> Long,
) : BeamPlayer,
    Player.Listener {
    /** What the television is doing; null while [local] is the player. */
    private val remote = MutableStateFlow<PlaybackUiState?>(null)
    override val state: StateFlow<PlaybackUiState> =
        combine(local.state, remote) { here, there -> there ?: here }
            .stateIn(scope, SharingStarted.Eagerly, local.state.value)

    private val reporter = ProgressReporter(repository, scope)
    private var receiver: CastReceiver? = null

    /** What was last asked for, and what the television was given for it. */
    private var asked: PlaybackRequest? = null
    private var handedOver: CastHandover? = null

    private var handingOver: Job? = null
    private var renewal: Job? = null
    private var ticker: Job? = null

    /**
     * Whether the television has begun what it was last given. Until then an
     * idle one is one that has not got to it, not one that has stopped.
     */
    private var hasBegun = false

    init {
        scope.launch {
            receivers.connected.collect { now -> if (now == null) onDisconnected() else onConnected(now) }
        }
    }

    override suspend fun play(request: PlaybackRequest) {
        val receiver = receiver ?: return local.play(request)
        handOver(receiver, request, atMs = null).join()
    }

    override fun resume(): Unit = receiver.driving(local::resume) { it.play() }

    override fun pause(): Unit = receiver.driving(local::pause) { it.pause() }

    override fun seekTo(positionMs: Long): Unit =
        receiver.driving({ local.seekTo(positionMs) }) {
            it.seekTo(positionMs.coerceAtLeast(0L))
            follow(it)
            report()
        }

    override fun seekBy(deltaMs: Long): Unit =
        receiver.driving({ local.seekBy(deltaMs) }) {
            val duration = remote.value?.durationMs?.takeIf { known -> known > 0L } ?: Long.MAX_VALUE
            seekTo((it.currentPosition + deltaMs).coerceIn(0L, duration))
        }

    override fun setSpeed(speed: Float): Unit =
        receiver.driving({ local.setSpeed(speed) }) { it.setPlaybackSpeed(speed) }

    /** A television plays the file's own first choice of sound. */
    override fun selectAudioTrack(id: String): Unit = receiver.driving({ local.selectAudioTrack(id) }) {}

    /** Subtitle files need the session, so a television is not given any. */
    override fun selectSubtitleTrack(id: String?): Unit = receiver.driving({ local.selectSubtitleTrack(id) }) {}

    override suspend fun switchSource(
        fileId: String,
        trigger: SwitchTrigger,
    ) {
        val receiver = receiver
        val playing = remote.value
        val request = playing?.request
        if (receiver == null || request == null) return local.switchSource(fileId, trigger)
        val atMs =
            if (playing.parts.isEmpty()) {
                playing.positionMs
            } else {
                partAbsoluteMs(playing.parts, playing.partIndex.toUInt(), playing.positionMs)
            }
        handOver(receiver, request.copy(fileId = fileId), atMs).join()
    }

    override fun stop() {
        handingOver?.cancel()
        stopFollowing()
        if (remote.value != null) {
            receiver?.player?.stop()
            receiver?.player?.clearMediaItems()
        }
        forget()
        local.stop()
    }

    override fun release() {
        stop()
        local.release()
    }

    private fun onConnected(connected: CastReceiver) {
        receiver = connected
        connected.player.addListener(this)
        val here = local.state.value
        val request = here.request ?: return
        if (here.hasEnded) return
        local.pause()
        handOver(
            connected,
            request.copy(
                fileId = here.part?.fileId ?: request.fileId,
                startPositionSecs = here.positionMs / MILLIS_PER_SECOND,
            ),
            atMs = null,
        )
    }

    /**
     * The viewer is back on this device. The title comes back where the
     * television left it, and paused: a phone in a pocket must not start
     * talking because a television was switched off.
     */
    private fun onDisconnected() {
        val left = receiver ?: return
        receiver = null
        left.player.removeListener(this)
        handingOver?.cancel()
        stopFollowing()
        val resumed = whereItWasLeft()
        forget()
        // Still loaded here when the television never took it.
        if (resumed == null || local.state.value.request != null) return
        scope.launch {
            local.play(resumed)
            local.pause()
        }
    }

    /**
     * The version asked for rather than the one the television could play,
     * where a moment in one is the same moment in the other.
     */
    private fun whereItWasLeft(): PlaybackRequest? {
        val playing = remote.value ?: return null
        val request = playing.request ?: return null
        val handedOver = handedOver ?: return asked
        val isWhole = playing.parts.size == 1 && handedOver.askedPartCount == 1
        return request.copy(
            fileId = asked?.fileId?.takeIf { isWhole } ?: playing.part?.fileId ?: request.fileId,
            startPositionSecs = playing.positionMs / MILLIS_PER_SECOND,
        )
    }

    private fun handOver(
        receiver: CastReceiver,
        request: PlaybackRequest,
        atMs: Long?,
    ): Job {
        handingOver?.cancel()
        stopFollowing()
        asked = request
        handedOver = null
        remote.value =
            PlaybackUiState(
                request = request,
                isBuffering = true,
                positionMs = (request.startPositionSecs * MILLIS_PER_SECOND).toLong(),
                castingTo = receiver.name,
            )
        return scope
            .launch {
                try {
                    val handover = repository.castHandover(request, atMs)
                    if (handover == null) {
                        fail(
                            PlaybackFailure(uiText(R.string.media_cast_unplayable, receiver.name), isRetryable = false),
                        )
                        return@launch
                    }
                    val links = handover.links(repository, resources)
                    local.stop()
                    handedOver = handover
                    val index = handover.start.index.toInt()
                    remote.value =
                        PlaybackUiState(
                            request = handover.request,
                            isBuffering = true,
                            positionMs = handover.start.offsetMs,
                            durationMs = handover.parts[index].durationMs(),
                            parts = handover.parts,
                            partIndex = index,
                            partCount = handover.parts.size,
                            castingTo = receiver.name,
                        )
                    receiver.player.playWhenReady = true
                    load(receiver, links, index, handover.start.offsetMs)
                    sessions.open()
                    startTicker(receiver)
                } catch (failure: BeamException) {
                    fail(failure.toFailure().asPlaybackFailure())
                }
            }.also { handingOver = it }
    }

    private fun load(
        receiver: CastReceiver,
        links: CastLinks,
        index: Int,
        positionMs: Long,
    ) {
        hasBegun = false
        receiver.player.setMediaItems(links.items, index, positionMs)
        receiver.player.prepare()
        renewal = scope.launch { renewBefore(links.expiresAtUnix, receiver) }
    }

    /** Give the television fresh links, at the same moment, before the ones it has expire. */
    private suspend fun renewBefore(
        expiresAtUnix: Long,
        receiver: CastReceiver,
    ) {
        delay(grantRenewalDelaySecs(expiresAtUnix, nowUnix()).toLong() * MILLIS_PER_SECOND.toLong())
        while (true) {
            val links =
                try {
                    handedOver?.links(repository, resources) ?: return
                } catch (_: BeamException) {
                    // The film plays on with the links it has while there is
                    // still time to try again.
                    delay(RENEWAL_RETRY_MS)
                    continue
                }
            val player = receiver.player
            return load(receiver, links, player.currentMediaItemIndex, player.currentPosition)
        }
    }

    private fun startTicker(receiver: CastReceiver) {
        ticker =
            scope.launch {
                while (isActive) {
                    follow(receiver.player)
                    delay(POSITION_POLL_MS)
                }
            }
    }

    override fun onEvents(
        player: Player,
        events: Player.Events,
    ): Unit = follow(player)

    /** Take the television's word for where it is. */
    private fun follow(player: Player) {
        val before = remote.value ?: return
        if (handedOver == null || before.error != null || before.hasEnded) return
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
        remote.value =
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

    /**
     * The television has nothing more to play. Cast says the same for a title
     * that finished and one it gave up on, so where it had got to decides.
     */
    private fun finish(before: PlaybackUiState) {
        val hasEnded =
            before.partIndex == before.parts.lastIndex &&
                before.durationMs > 0L &&
                before.positionMs >= before.durationMs - END_MARGIN_MS
        stopFollowing()
        if (hasEnded) {
            remote.value = before.copy(isPlaying = false, isBuffering = false, hasEnded = true)
        } else {
            fail(
                PlaybackFailure(
                    uiText(R.string.media_cast_stopped, before.castingTo.orEmpty()),
                    isRetryable = false,
                ),
            )
        }
    }

    private fun fail(failure: PlaybackFailure) {
        remote.update { it?.copy(error = failure, isPlaying = false, isBuffering = false) }
    }

    private fun stopFollowing() {
        ticker?.cancel()
        renewal?.cancel()
        reporter.stop()
        report()
    }

    private fun forget() {
        remote.value = null
        asked = null
        handedOver = null
    }

    private fun sample(): PlaybackPosition? =
        remote.value?.let { PlaybackPosition(it.positionMs, it.durationMs.takeIf { known -> known > 0L }) }

    /** Send the position now. Nothing to send before the television has begun, or once it has ended. */
    private fun report() {
        val playing = remote.value ?: return
        if (!hasBegun || playing.hasEnded) return
        val fileId = playing.part?.fileId ?: return
        sample()?.let { reporter.forceReport(fileId, it) }
    }

    /** [there] on the television's player while one is connected, else [here]. */
    private inline fun CastReceiver?.driving(
        here: () -> Unit,
        there: (Player) -> Unit,
    ) {
        if (this == null) here() else there(player)
    }

    private companion object {
        const val POSITION_POLL_MS = 500L
        const val RENEWAL_RETRY_MS = 60_000L

        /** A receiver stops a moment short of a file's stated length. */
        const val END_MARGIN_MS = 5_000L
    }
}

private fun uniffi.beam_client_core.PlaybackPart.durationMs(): Long =
    durationSecs?.let { (it * MILLIS_PER_SECOND).toLong() } ?: PlaybackUiState.UNKNOWN_DURATION
