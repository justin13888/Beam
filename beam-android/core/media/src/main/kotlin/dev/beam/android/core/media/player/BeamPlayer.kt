package dev.beam.android.core.media.player

import dev.beam.android.core.model.PlaybackRequest
import kotlinx.coroutines.flow.StateFlow
import uniffi.beam_client_core.SwitchTrigger

/**
 * The player, as every screen above it sees one.
 *
 * An interface rather than ExoPlayer directly, for the reason the whole module
 * graph is shaped this way: the player screen's tests then run on the JVM
 * against a fake, with no `MediaCodec`, no `Looper`, and no native library.
 * Robolectric can host ExoPlayer, but not decode, so a fake is the only way to
 * assert on what happens *after* playback ends -- which is where the
 * interesting behaviour lives.
 */
public interface BeamPlayer {
    /** What the player is doing now. */
    public val state: StateFlow<PlaybackUiState>

    /** What this device measures of the file it plays, as of now; null while it plays none. */
    public fun stats(): PlaybackStats?

    /** How playback of this title has gone on this device. */
    public fun history(): PlaybackHistory

    /** Load a title and begin, resuming from [PlaybackRequest.startPositionSecs]. */
    public suspend fun play(request: PlaybackRequest)

    /** Resume after a pause. */
    public fun resume()

    /** Try again after a failure, from where playback stopped. */
    public suspend fun retry()

    /**
     * Read the beginning of a file that is likely to be played next, so that
     * [play] finds it here. Reports nothing: it was not played. Cancelling the
     * call stops the reading.
     */
    public suspend fun readOpening(
        titleId: String,
        fileId: String,
    )

    /** Whether a file is downloaded in full, and so plays without a connection. */
    public suspend fun isOnDevice(fileId: String): Boolean

    /** Pause, and report the position immediately. */
    public fun pause()

    /** Seek to an absolute position, and report it immediately. */
    public fun seekTo(positionMs: Long)

    /** Move by a signed delta, clamped to the item. */
    public fun seekBy(deltaMs: Long)

    /** Set playback speed, where 1.0 is normal. */
    public fun setSpeed(speed: Float)

    /** Choose an audio track by [TrackOption.id]. */
    public fun selectAudioTrack(id: String)

    /** Choose a subtitle track, or null to turn subtitles off. */
    public fun selectSubtitleTrack(id: String?)

    /**
     * Switch to a different file of the same title, holding position.
     *
     * A discrete action, never a silent one: Beam does not transcode and does
     * not do adaptive bitrate ([ADR-0004]), so changing quality means changing
     * which file is being read. The viewer asks for it, or the player screen
     * does on their behalf after [PlaybackUiState.isRebufferingSustained], and
     * says so. Position is preserved because the alternative -- restarting the
     * title because the viewer wanted a smaller file -- is indefensible.
     *
     * [trigger] is who chose the file -- [SwitchTrigger.MANUAL] for the viewer,
     * [SwitchTrigger.AUTO] for a downgrade the screen made for them -- which is
     * what the switch is counted under in playback telemetry.
     */
    public suspend fun switchSource(
        fileId: String,
        trigger: SwitchTrigger,
    )

    /** Stop, report the final position, and release the decoder. */
    public fun stop()

    /** Release everything. The instance is unusable afterwards. */
    public fun release()
}
