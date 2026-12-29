// Media3's load control is @UnstableApi, as in ExoBeamPlayer.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.trackselection.ExoTrackSelection
import uniffi.beam_client_core.BufferGoal
import uniffi.beam_client_core.bufferGoal

/**
 * ExoPlayer's own load control, reading as far ahead as the core says for the
 * file that plays and the connection it comes over.
 *
 * How much has to be buffered to start, and to go on after a stall, stays
 * ExoPlayer's. ExoPlayer keeps its buffers on the app's heap, so
 * [memoryBytes] is what that may grow to.
 */
internal class FilmLoadControl(
    private val memoryBytes: Long = Runtime.getRuntime().maxMemory(),
) : DefaultLoadControl() {
    /** Written on the main thread, read on the playback one. */
    @Volatile
    var goal: BufferGoal = bufferGoal(null, memoryBytes.toULong(), isMetered = false)
        private set

    /** Size the buffer for a file that averages [averageBps], where that is known. */
    fun sizeFor(
        averageBps: ULong?,
        isMetered: Boolean,
    ) {
        goal = bufferGoal(averageBps, memoryBytes.toULong(), isMetered)
    }

    override fun shouldContinueLoading(parameters: LoadControl.Parameters): Boolean {
        // Never less than ExoPlayer waits for, or it would wait for good: a
        // film of a very high rate reaches the goal in a second or two.
        val neededUs =
            Util.getMediaDurationForPlayoutDuration(
                Util.msToUs(DEFAULT_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS.toLong()),
                parameters.playbackSpeed,
            )
        val aheadUs = maxOf(Util.msToUs(goal.aheadMs.toLong()), neededUs)
        return parameters.bufferedDurationUs < aheadUs &&
            getAllocator(parameters.playerId).totalBytesAllocated < goal.aheadBytes.toLong()
    }

    /** Playback also starts once this much is held, however short a time it lasts. */
    override fun calculateTargetBufferBytes(
        parameters: LoadControl.Parameters,
        trackSelectionArray: Array<out ExoTrackSelection?>,
    ): Int = goal.aheadBytes.toInt()
}
