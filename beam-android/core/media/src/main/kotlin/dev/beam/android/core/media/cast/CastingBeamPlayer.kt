package dev.beam.android.core.media.cast

import android.content.res.Resources
import androidx.media3.common.Player
import dev.beam.android.core.ffi.repository.PlaybackRepository
import dev.beam.android.core.ffi.toFailure
import dev.beam.android.core.media.R
import dev.beam.android.core.media.player.BeamPlayer
import dev.beam.android.core.media.player.PlaybackFailure
import dev.beam.android.core.media.player.PlaybackHistory
import dev.beam.android.core.media.player.PlaybackStats
import dev.beam.android.core.media.player.PlaybackUiState
import dev.beam.android.core.media.player.asPlaybackFailure
import dev.beam.android.core.media.session.PlaybackSessionConnector
import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.uiText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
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
) : BeamPlayer {
    private var renewal: Job? = null
    private val television = CastFollower(repository, scope, onStopped = { renewal?.cancel() })
    override val state: StateFlow<PlaybackUiState> =
        combine(local.state, television.state) { here, there -> there ?: here }
            .stateIn(scope, SharingStarted.Eagerly, local.state.value)

    private var receiver: CastReceiver? = null

    /** What was last asked for, and what the television was given for it. */
    private var asked: PlaybackRequest? = null
    private var askedAtMs: Long? = null
    private var handedOver: CastHandover? = null

    private var handingOver: Job? = null

    init {
        scope.launch {
            receivers.connected.collect { now -> if (now == null) onDisconnected() else onConnected(now) }
        }
    }

    override fun stats(): PlaybackStats? = if (receiver == null) local.stats() else null

    /** A television's own waits are not this device's to know. */
    override fun history(): PlaybackHistory = if (receiver == null) local.history() else PlaybackHistory()

    override suspend fun play(request: PlaybackRequest) {
        val receiver = receiver ?: return local.play(request)
        handOver(receiver, request, atMs = null).join()
    }

    override fun resume(): Unit = receiver.driving(local::resume) { it.play() }

    override suspend fun retry() {
        val receiver = receiver ?: return local.retry()
        val asked = asked ?: return
        handOver(receiver, asked, askedAtMs).join()
    }

    /** A television fetches the file itself. */
    override suspend fun readOpening(
        titleId: String,
        fileId: String,
    ) {
        if (receiver == null) local.readOpening(titleId, fileId)
    }

    override suspend fun isOnDevice(fileId: String): Boolean = local.isOnDevice(fileId)

    override fun pause(): Unit = receiver.driving(local::pause) { it.pause() }

    override fun seekTo(positionMs: Long): Unit =
        receiver.driving({ local.seekTo(positionMs) }) {
            it.seekTo(positionMs.coerceAtLeast(0L))
            television.follow(it)
            television.report()
        }

    override fun seekBy(deltaMs: Long): Unit =
        receiver.driving({ local.seekBy(deltaMs) }) {
            val duration =
                television.state.value
                    ?.durationMs
                    ?.takeIf { known -> known > 0L } ?: Long.MAX_VALUE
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
        val playing = television.state.value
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
        television.stop()
        if (television.state.value != null) receiver?.player?.empty()
        forget()
        local.stop()
    }

    override fun release() {
        stop()
        local.release()
    }

    private fun onConnected(connected: CastReceiver) {
        receiver = connected
        connected.player.addListener(television)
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
        left.player.removeListener(television)
        handingOver?.cancel()
        television.stop()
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
        val playing = television.state.value ?: return null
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
        television.stop()
        asked = request
        askedAtMs = atMs
        handedOver = null
        television.expect(request.expectedOn(receiver))
        return scope
            .launch {
                try {
                    val handover = repository.castHandover(request, atMs)
                    if (handover == null) {
                        refuse(
                            receiver,
                            PlaybackFailure(uiText(R.string.media_cast_unplayable, receiver.name), isRetryable = false),
                        )
                        return@launch
                    }
                    val links = handover.links(repository, resources)
                    local.stop()
                    handedOver = handover
                    val index = handover.start.index.toInt()
                    television.expect(
                        PlaybackUiState(
                            request = handover.request,
                            isBuffering = true,
                            positionMs = handover.start.offsetMs,
                            durationMs = handover.parts[index].durationMs(),
                            parts = handover.parts,
                            partIndex = index,
                            partCount = handover.parts.size,
                            castingTo = receiver.name,
                        ),
                    )
                    receiver.player.playWhenReady = true
                    load(receiver, links, index, handover.start.offsetMs)
                    sessions.open()
                    television.start(receiver.player)
                } catch (failure: BeamException) {
                    refuse(receiver, failure.toFailure().asPlaybackFailure())
                }
            }.also { handingOver = it }
    }

    /**
     * The television cannot have what was asked for. It may still be playing
     * the title before, which nobody follows any longer, so it is stopped.
     */
    private fun refuse(
        receiver: CastReceiver,
        failure: PlaybackFailure,
    ) {
        television.fail(failure)
        receiver.player.empty()
    }

    private fun load(
        receiver: CastReceiver,
        links: CastLinks,
        index: Int,
        positionMs: Long,
    ) {
        television.onLoading()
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

    private fun forget() {
        television.expect(null)
        asked = null
        handedOver = null
    }

    private companion object {
        const val RENEWAL_RETRY_MS = 60_000L
    }
}
