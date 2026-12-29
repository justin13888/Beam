package dev.beam.android.core.media.player

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import uniffi.beam_client_core.RebufferMonitorInterface
import uniffi.beam_client_core.ReportedStall
import uniffi.beam_client_core.StallCause
import uniffi.beam_client_core.stallCause

/**
 * Follows each wait for data, finds out what it waits for, and tells the
 * core's rebuffer detector of those that were the link's fault.
 *
 * A stall whose cause is an outage or a slow decoder is excused: no smaller
 * file would have spared the viewer it. A server that is gone often says
 * nothing, so once a wait has lasted a while with no read having failed the
 * server is asked, and asked again for as long as the wait lasts.
 *
 * Main thread only.
 */
internal class StallWatch(
    private val rebuffers: RebufferMonitorInterface,
    private val scope: CoroutineScope,
    private val player: Player,
    private val listener: Listener,
) {
    /** What the watch reads from the player. */
    interface Player {
        /** The player's monotonic clock. */
        fun nowMs(): Long

        /** How much film is left to play. */
        fun bufferedMs(): Long

        /** Whether reads are known to fail, or the device to be offline. */
        fun isCutOff(): Boolean

        /** The server's own answer, or none in time. */
        suspend fun isServerReachable(): Boolean
    }

    interface Listener {
        /** The link does not carry this file. */
        fun onSustained()

        /** The server was found to be gone, or back, while playback waits. */
        fun onReachabilityChanged()

        fun onStallEnded(durationMs: Long)
    }

    private class Stall(
        val startedAtMs: Long,
    ) {
        /** What it waits for, once that is known not to be the link. */
        var excuse: StallCause? = null

        /** Whether the detector has already been told to forget it. */
        var isExcused = false
    }

    private var waitingSinceMs: Long? = null
    private var stall: Stall? = null

    /** The server's answer during this wait, and when it was last asked. */
    private var answer: Boolean? = null
    private var askedAtMs = 0L
    private var asking: Job? = null

    /** The stall the detector's verdict fell on, until its cause is known. */
    private var judged: Stall? = null

    private val ended = mutableListOf<Pair<Stall, Long>>()

    /** Whether playback waits on a server that was asked and did not answer. */
    val isServerGone: Boolean get() = waitingSinceMs != null && answer == false

    val isStalled: Boolean get() = stall != null

    /** Playback waits for data, for whatever reason. */
    fun waitStarted() {
        if (waitingSinceMs != null) return
        waitingSinceMs = player.nowMs()
        answer = null
    }

    /** It waits no longer, or is not meant to be playing. */
    fun waitEnded() {
        waitingSinceMs = null
        stallEnded()
    }

    /** The wait is one the viewer did not ask for: the film ran out as it played. */
    fun stallStarted() {
        if (stall != null) return
        val now = player.nowMs()
        val started = Stall(now)
        stall = started
        look(started)
        judge(rebuffers.stallStarted(now.toULong()))
    }

    private fun stallEnded() {
        val ending = stall ?: return
        stall = null
        val now = player.nowMs()
        val durationMs = (now - ending.startedAtMs).coerceAtLeast(0L)
        ended += ending to durationMs
        listener.onStallEnded(durationMs)
        val isSustained = rebuffers.stallEnded(now.toULong())
        if (ending.excuse != null) excuse(ending) else judge(isSustained, ending)
    }

    /** Time has passed. A stall that never ends says nothing more by itself. */
    fun tick() {
        val now = player.nowMs()
        stall?.let {
            look(it)
            judge(rebuffers.poll(now.toULong()))
        }
        val since = waitingSinceMs ?: return
        if (!player.isCutOff() && now - maxOf(since, askedAtMs) >= ASK_SERVER_AFTER_MS) ask()
    }

    /** Another file plays: what the last one's stalls said of it says nothing of this one. */
    fun fileChanged() {
        rebuffers.reset()
        waitingSinceMs = null
        stall = null
        judged = null
    }

    /** Another title plays. */
    fun titleChanged() = ended.clear()

    /** Every stall of the title, its time counted from [fromMs]. */
    fun report(fromMs: Long): List<ReportedStall> =
        (ended + listOfNotNull(stall?.let { it to player.nowMs() - it.startedAtMs })).map { (stall, durationMs) ->
            ReportedStall(
                atMs = (stall.startedAtMs - fromMs).coerceAtLeast(0L).toULong(),
                durationMs = durationMs.coerceAtLeast(0L).toULong(),
                cause = stall.excuse ?: StallCause.SLOW_LINK,
            )
        }

    /** What [stall] waits for, by what is known now. Once it is not the link, it stays so. */
    private fun look(stall: Stall) {
        val isReachable = if (player.isCutOff()) false else answer
        stallCause(player.bufferedMs().toULong(), isReachable)
            .takeIf { it != StallCause.SLOW_LINK }
            ?.let { stall.excuse = it }
    }

    private fun judge(
        isSustained: Boolean,
        on: Stall? = stall,
    ) {
        if (!isSustained || on == null) return
        when {
            on.excuse != null -> {
                excuse(on)
            }

            answer == true -> {
                listener.onSustained()
            }

            else -> {
                judged = on
                ask()
            }
        }
    }

    private fun excuse(stall: Stall) {
        if (stall.isExcused) return
        stall.isExcused = true
        rebuffers.excuseStall()
    }

    private fun ask() {
        if (asking?.isActive == true) return
        askedAtMs = player.nowMs()
        asking =
            scope.launch {
                val isReachable = player.isServerReachable()
                askedAtMs = player.nowMs()
                val before = answer
                answer = isReachable
                val on = judged
                judged = null
                stall?.let(::look)
                if (on != null) {
                    if (!isReachable) on.excuse = on.excuse ?: StallCause.OUTAGE
                    judge(isSustained = true, on)
                }
                if (before != isReachable && waitingSinceMs != null) listener.onReachabilityChanged()
            }
    }

    private companion object {
        /** The core's `ASK_SERVER_AFTER_MS`, which it does not export. */
        const val ASK_SERVER_AFTER_MS = 5_000L
    }
}
