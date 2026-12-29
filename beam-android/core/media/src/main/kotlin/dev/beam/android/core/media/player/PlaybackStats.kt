// Media3's analytics surface is @UnstableApi, as in ExoBeamPlayer.
@file:UnstableApi

package dev.beam.android.core.media.player

import androidx.media3.common.Format
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.analytics.AnalyticsListener

/**
 * What the player on this device measures of the file it has open.
 *
 * Shown to a viewer who asks, and copied by them to be pasted in public: it
 * holds nothing that says who is watching, what, or from which server.
 */
public data class PlaybackStats(
    /** The video stream, or null while none is selected. */
    val video: VideoStream? = null,
    /** The audio stream, or null while none is selected. */
    val audio: AudioStream? = null,
    /** The device's name for the decoder in use (`c2.qti.hevc.decoder`). */
    val videoDecoder: String? = null,
    val audioDecoder: String? = null,
    /** Frames that came too late to be shown, and all there were to show. */
    val droppedFrames: Int? = null,
    val totalFrames: Int? = null,
    /** The pixels the picture is drawn in. */
    val surfaceWidth: Int? = null,
    val surfaceHeight: Int? = null,
    /** How far ahead of the viewer is buffered. */
    val bufferedMs: Long = 0L,
    /** What the connection delivers; null until something has come over one. */
    val connectionBitsPerSecond: Long? = null,
    /** How often this file stopped for want of data, and for how long together. */
    val stallCount: Int = 0,
    val stalledMs: Long = 0L,
) {
    /** A video stream, each part of it null where the file does not say. */
    public data class VideoStream(
        val codec: String?,
        val width: Int?,
        val height: Int?,
        val frameRate: Float?,
    )

    /** An audio stream, each part of it null where the file does not say. */
    public data class AudioStream(
        val codec: String?,
        val channels: Int?,
        val sampleRate: Int?,
    )
}

/** Gathers [PlaybackStats] from [player], which says some of it only as it happens. */
internal class PlaybackStatsCollector(
    private val player: ExoPlayer,
) : AnalyticsListener {
    private var videoDecoder: String? = null
    private var audioDecoder: String? = null
    private var connectionBitsPerSecond: Long? = null
    private var stallCount = 0
    private var stalledMs = 0L

    init {
        player.addAnalyticsListener(this)
    }

    /** Another file plays. A decoder may be kept for it, and the connection is the same one. */
    fun onFileChanged() {
        stallCount = 0
        stalledMs = 0L
    }

    fun onStalled(durationMs: Long) {
        stallCount++
        stalledMs += durationMs
    }

    fun read(): PlaybackStats {
        val frames = player.videoDecoderCounters?.also { it.ensureUpdated() }
        val surface = player.surfaceSize.takeIf { it.width > 0 && it.height > 0 }
        return PlaybackStats(
            video =
                player.videoFormat?.let {
                    PlaybackStats.VideoStream(
                        codec = it.codecName(),
                        width = it.width.orNull(),
                        height = it.height.orNull(),
                        frameRate = it.frameRate.takeIf { rate -> rate > 0f },
                    )
                },
            audio =
                player.audioFormat?.let {
                    PlaybackStats.AudioStream(
                        codec = it.codecName(),
                        channels = it.channelCount.orNull(),
                        sampleRate = it.sampleRate.orNull(),
                    )
                },
            videoDecoder = videoDecoder,
            audioDecoder = audioDecoder,
            droppedFrames = frames?.droppedBufferCount,
            totalFrames = frames?.let { it.renderedOutputBufferCount + it.droppedBufferCount },
            surfaceWidth = surface?.width,
            surfaceHeight = surface?.height,
            bufferedMs = player.totalBufferedDuration.coerceAtLeast(0L),
            connectionBitsPerSecond = connectionBitsPerSecond,
            stallCount = stallCount,
            stalledMs = stalledMs,
        )
    }

    override fun onVideoDecoderInitialized(
        eventTime: AnalyticsListener.EventTime,
        decoderName: String,
        initializedTimestampMs: Long,
        initializationDurationMs: Long,
    ) {
        videoDecoder = decoderName
    }

    override fun onVideoDecoderReleased(
        eventTime: AnalyticsListener.EventTime,
        decoderName: String,
    ) {
        videoDecoder = null
    }

    override fun onAudioDecoderInitialized(
        eventTime: AnalyticsListener.EventTime,
        decoderName: String,
        initializedTimestampMs: Long,
        initializationDurationMs: Long,
    ) {
        audioDecoder = decoderName
    }

    override fun onAudioDecoderReleased(
        eventTime: AnalyticsListener.EventTime,
        decoderName: String,
    ) {
        audioDecoder = null
    }

    override fun onBandwidthEstimate(
        eventTime: AnalyticsListener.EventTime,
        totalLoadTimeMs: Int,
        totalBytesLoaded: Long,
        bitrateEstimate: Long,
    ) {
        connectionBitsPerSecond = bitrateEstimate
    }
}

/** `hevc` for `video/hevc`. */
private fun Format.codecName(): String? = sampleMimeType?.substringAfter('/')

private fun Int.orNull(): Int? = takeIf { it != Format.NO_VALUE }
