package dev.beam.android.core.ffi.repository

import uniffi.beam_client_core.ContinueWatchingEntry
import uniffi.beam_client_core.DeviceProfile
import uniffi.beam_client_core.HistoryPage
import uniffi.beam_client_core.MediaGrant
import uniffi.beam_client_core.MediaSourceView
import uniffi.beam_client_core.PlaybackHttpConfig
import uniffi.beam_client_core.PlaybackPlan
import uniffi.beam_client_core.ProgressDrain
import uniffi.beam_client_core.ProgressOutcome
import uniffi.beam_client_core.QualityPolicy
import uniffi.beam_client_core.SourceSelection

/** Choosing what to play, playing it, and recording where the viewer got to. */
public interface PlaybackRepository {
    /** Tell the core what this device can decode. */
    public suspend fun setDeviceProfile(profile: DeviceProfile)

    /** Every file behind a title, playable or not. */
    public suspend fun sources(mediaId: String): List<MediaSourceView>

    /**
     * The file to play, plus why, plus why each other file was rejected.
     *
     * [linkBps] is the speed of the link ([linkSpeed]), where it is known.
     */
    public suspend fun selectSource(
        mediaId: String,
        policy: QualityPolicy,
        linkBps: ULong?,
    ): SourceSelection

    /**
     * The speed of [network]'s link to the active server, in bits per second:
     * the one measured lately, or else one measured now where [mayMeasure]
     * allows the few megabytes that takes. Null where neither says.
     */
    public suspend fun linkSpeed(
        network: String,
        mayMeasure: Boolean,
    ): ULong?

    /**
     * The speed to choose the next episode by while one plays: the last one
     * measured on [network], as measuring now would take from the film. Null
     * where it was not measured.
     */
    public suspend fun linkSpeedWhilePlaying(network: String): ULong?

    /** Whether the active server answers at all, asked when a player has waited long enough to wonder. */
    public suspend fun isServerReachable(): Boolean

    /**
     * A smaller file of [titleId] (a movie or an episode) to fall back to after
     * sustained rebuffering on [currentFileId], or null when nothing smaller
     * plays on this device.
     */
    public suspend fun downgradeSource(
        titleId: String,
        currentFileId: String,
    ): SourceSelection?

    /** URL, headers and pins for the platform player to fetch bytes itself. */
    public suspend fun playbackConfig(fileId: String): PlaybackHttpConfig

    /**
     * Every part of the source [fileId] belongs to, in order, with which to
     * start in, and the headers and pins to fetch them with.
     *
     * [titleId] is the movie or episode the file belongs to; null, or a
     * lookup that fails, plans the download holding [fileId], or it alone.
     */
    public suspend fun playbackPlan(
        titleId: String?,
        fileId: String,
    ): PlaybackPlan

    /** The recorded plan of the download holding [fileId], read with no session or server; null without one. */
    public suspend fun downloadedPlaybackPlan(fileId: String): PlaybackPlan?

    /**
     * Ask the active server for a sign of life, so that a stream the player
     * could not open is explained by the core. See [ServerRepository.probe].
     */
    public suspend fun probeActiveServer()

    /** Mark a movie, an episode, a season or a whole show watched. */
    public suspend fun markWatched(id: String)

    /** Mark a movie, an episode, a season or a whole show unwatched. */
    public suspend fun markUnwatched(id: String)

    /**
     * Partially-watched titles to resume, and the next episode to start of
     * each show the viewer finished an episode of
     * ([ContinueWatchingEntry.isNextUp]), newest first.
     */
    public suspend fun continueWatching(limit: UInt?): List<ContinueWatchingEntry>

    /** One page of watch history: [first] rows after the page whose end cursor is [after]. */
    public suspend fun history(
        first: UInt?,
        after: String?,
    ): HistoryPage

    /** Report where the viewer is, subject to the shared throttle. */
    public suspend fun reportProgress(
        fileId: String,
        positionSecs: Double,
        durationSecs: Double?,
        force: Boolean,
    ): ProgressOutcome

    /**
     * Send every queued position that is due, each to the server that owns
     * it, and answer when another drain is worth running
     * ([ProgressDrain.retryInSecs], `null` once nothing a drain could send
     * is left). Throws only when a queue could not be read.
     */
    public suspend fun drainProgress(): ProgressDrain

    /**
     * Seconds to wait before retrying a drain that threw for the [attempt]th
     * time in a row: the core's own back-off, since a drain that threw
     * backed nothing off and so named no wait.
     */
    public fun progressRetryDelaySecs(attempt: UInt): ULong

    /**
     * Where Play starts [fileId] from the last position this device recorded
     * for it, by the core's start rule: 0 where it recorded none, or one near
     * the end. Asks nothing of the network -- it is what an offline Play
     * resumes from. Throws only when the device's record could not be read.
     */
    public suspend fun localStartPositionSecs(fileId: String): Double

    /**
     * A link to [fileId] that a television or another app can open by itself.
     *
     * It carries a grant to this one file for a few hours and never the
     * session (ADR-0022), so it is the only address of a file that may leave
     * the app.
     */
    public suspend fun mediaGrant(fileId: String): MediaGrant
}
