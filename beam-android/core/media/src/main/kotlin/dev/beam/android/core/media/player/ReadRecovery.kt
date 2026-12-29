// Media3's loading surface is @UnstableApi, as in ExoBeamPlayer.
@file:UnstableApi

package dev.beam.android.core.media.player

import android.os.Handler
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import uniffi.beam_client_core.ReadFailure
import uniffi.beam_client_core.RecoveryMonitorInterface
import uniffi.beam_client_core.RecoveryStep
import uniffi.beam_client_core.StopCause
import uniffi.beam_client_core.readFailureForStatus
import java.io.IOException

/**
 * What ExoPlayer does about a read of the film that failed: what the core's
 * recovery rule says.
 *
 * ExoPlayer keeps its buffer and its place while a load waits to be tried
 * again, so a retry here costs the viewer nothing. It asks on its playback
 * thread; [listener] is told on the main one. A read of anything but the film,
 * such as a subtitle file, and a failure that is not the connection's, such as
 * a file that cannot be parsed, are left to ExoPlayer's own rule.
 */
internal class ReadRecovery(
    private val monitor: RecoveryMonitorInterface,
    looper: Looper,
    private val nowMs: () -> Long,
    private val listener: Listener,
) : DefaultLoadErrorHandlingPolicy(
        // How many failures ExoPlayer rides out before it reports one while
        // still trying: when to stop is the core's to say.
        Int.MAX_VALUE,
    ) {
    interface Listener {
        /** The film's reads began to fail, failed again, or go through again. */
        fun onReadsChanged()

        /** Trying again is over, because of [cause]; [error] is the last failure. */
        fun onGaveUp(
            cause: StopCause,
            error: IOException,
        )
    }

    private val main = Handler(looper)

    /** The URLs of the film being played, and which film that is. */
    @Volatile private var film: Set<String> = emptySet()

    @Volatile private var playing = 0

    /** How much film was left to play, and when that was so. */
    @Volatile private var buffered = Buffered(0L, 0L, isPlaying = false)

    /** Whether the last read of the film failed. */
    @Volatile var isRetrying = false
        private set

    /** Whether the film had run out when it did. Main thread, as are the two after it. */
    var isVisible = false
        private set

    /** Failed reads of this film tried again. */
    var retries = 0
        private set

    /** Why reading stopped for good, if it has. */
    var stopped: StopCause? = null
        private set

    /** Other files are about to be read, or the same ones afresh. */
    fun begin(urls: Set<String>) {
        playing++
        film = urls
        resume()
    }

    /** The same film is about to be read again, at the viewer's asking or the network's. */
    fun resume() {
        monitor.recovered()
        isRetrying = false
        isVisible = false
        stopped = null
    }

    /** Another title: what is counted starts over. */
    fun forgetRetries() {
        retries = 0
    }

    /** What the player has buffered, for the thread that may not ask it. */
    fun publishBuffered(
        durationMs: Long,
        isPlaying: Boolean,
    ) {
        buffered = Buffered(durationMs, nowMs(), isPlaying)
    }

    /** Whether a read was waiting to be tried again when the network came back. */
    fun networkReturned(): Boolean = monitor.networkReturned()

    /** Some of [url] has been read. Called on whichever thread read it. */
    fun onRead(url: String) {
        if (!isRetrying || url !in film) return
        isRetrying = false
        monitor.recovered()
        post {
            isVisible = false
            listener.onReadsChanged()
        }
    }

    override fun getRetryDelayMsFor(loadErrorInfo: LoadErrorHandlingPolicy.LoadErrorInfo): Long {
        val error = loadErrorInfo.exception
        val failure = error.readFailure()
        val url =
            loadErrorInfo.loadEventInfo.dataSpec.uri
                .toString()
        if (failure == null || url !in film) {
            return if (loadErrorInfo.errorCount > DEFAULT_MIN_LOADABLE_RETRY_COUNT) {
                C.TIME_UNSET
            } else {
                super.getRetryDelayMsFor(loadErrorInfo)
            }
        }
        val now = nowMs()
        return when (val step = monitor.readFailed(now.toULong(), buffered.leftAt(now).toULong(), failure)) {
            is RecoveryStep.Retry -> {
                isRetrying = true
                post {
                    retries++
                    isVisible = step.isVisible
                    listener.onReadsChanged()
                }
                step.afterMs.toLong()
            }

            is RecoveryStep.Stop -> {
                isRetrying = false
                post {
                    isVisible = false
                    stopped = step.cause
                    listener.onGaveUp(step.cause, error)
                }
                C.TIME_UNSET
            }
        }
    }

    /** On the main thread, unless another film has begun by then. */
    private fun post(action: () -> Unit) {
        val of = playing
        main.post { if (of == playing) action() }
    }

    private class Buffered(
        private val durationMs: Long,
        private val atMs: Long,
        private val isPlaying: Boolean,
    ) {
        /** What is left of it at [nowMs]: a film that plays uses it up. */
        fun leftAt(nowMs: Long): Long = (if (isPlaying) durationMs - (nowMs - atMs) else durationMs).coerceAtLeast(0L)
    }
}

/** What a failed read says of the connection; null where it is not the connection that failed. */
private fun IOException.readFailure(): ReadFailure? {
    httpStatus()?.let { return readFailureForStatus(it.toUShort()) }
    val isConnection =
        causes().any { it is HttpDataSource.HttpDataSourceException } &&
            causes().none { it is HttpDataSource.CleartextNotPermittedException }
    return if (isConnection) ReadFailure.NO_ANSWER else null
}
