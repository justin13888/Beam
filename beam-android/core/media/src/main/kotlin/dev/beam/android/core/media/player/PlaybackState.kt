package dev.beam.android.core.media.player

import dev.beam.android.core.model.PlaybackRequest
import dev.beam.android.core.model.UiText
import uniffi.beam_client_core.PlaybackPart

/** What the player is doing, as the UI needs to see it. */
public data class PlaybackUiState(
    /** What is loaded, or null before anything has been prepared. */
    val request: PlaybackRequest? = null,
    /** Whether the player intends to play, regardless of buffering. */
    val isPlaying: Boolean = false,
    /** Whether playback is stalled waiting for data. */
    val isBuffering: Boolean = false,
    /**
     * Whether the current file keeps stalling mid-playback, as the core's
     * rebuffer detector judges it: three stalls within a minute, or fifteen
     * seconds stalled within one. A single stall never sets it. Cleared when a
     * different file starts.
     */
    val isRebufferingSustained: Boolean = false,
    /** What the viewer is waiting for, once it is worth saying; null otherwise. */
    val interruption: PlaybackInterruption? = null,
    /**
     * Whether the film is short of data or its reads are failing, whether or
     * not the viewer can tell yet. Nothing else should be fetched meanwhile.
     */
    val isStruggling: Boolean = false,
    /** Whether the current item has finished. */
    val hasEnded: Boolean = false,
    /** Current position in milliseconds. */
    val positionMs: Long = 0L,
    /** Duration in milliseconds, or [UNKNOWN_DURATION] before it is known. */
    val durationMs: Long = UNKNOWN_DURATION,
    /** How far the buffer reaches, in milliseconds. */
    val bufferedPositionMs: Long = 0L,
    /** Playback speed, where 1.0 is normal. */
    val speed: Float = 1f,
    /** Selectable audio tracks. */
    val audioTracks: List<TrackOption> = emptyList(),
    /** Selectable subtitle tracks. Always carries an explicit "off". */
    val subtitleTracks: List<TrackOption> = emptyList(),
    /** Why playback stopped, phrased for a person. */
    val error: PlaybackFailure? = null,
    /** Which part of a multi-part source is playing, from 0. */
    val partIndex: Int = 0,
    /**
     * How many parts the source plays (issue #233); 1 for a whole file.
     * Position and duration are always the current part's: that is what the
     * server records progress against.
     */
    val partCount: Int = 1,
    /** Those parts, each with the chapters, skippable stretches and scrub previews its file has. */
    val parts: List<PlaybackPart> = emptyList(),
    /** The television playing it, by name; null while this device does. */
    val castingTo: String? = null,
) {
    /** The part playing. */
    public val part: PlaybackPart? get() = parts.getOrNull(partIndex)

    /** Whether another part of the same title follows this one. */
    public val hasLaterPart: Boolean get() = partIndex < partCount - 1

    /**
     * Fraction watched, or null while the duration is unknown.
     *
     * Null rather than zero: a scrubber that renders a confident 0% for an
     * unknown duration is worse than one that renders as indeterminate.
     */
    public val progress: Float?
        get() =
            if (durationMs > 0L) {
                (positionMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f)
            } else {
                null
            }

    /** Whether anything is loaded at all. */
    public val isIdle: Boolean get() = request == null

    public companion object {
        /** Media3's sentinel for "not yet known". */
        public const val UNKNOWN_DURATION: Long = -1L
    }
}

/** Why nothing plays just now, though playback has not given up. */
public enum class PlaybackInterruption {
    /** The connection failed, and is being tried again. */
    Reconnecting,

    /** The server was asked, and does not answer. */
    ServerUnreachable,
}

/** One selectable audio or subtitle track. */
public data class TrackOption(
    /** Stable identity within the current item. */
    val id: String,
    /** What to show in the picker. */
    val label: String,
    /** BCP-47 language tag, where the file declares one. */
    val language: String? = null,
    /** Whether this track is currently selected. */
    val isSelected: Boolean = false,
    /**
     * Whether the device can actually decode this track.
     *
     * A track the device cannot decode is still listed, greyed, rather than
     * hidden: a viewer looking for a commentary track that silently vanished
     * has no way to tell a missing track from an unplayable one.
     */
    val isSupported: Boolean = true,
)

/** Why playback stopped. */
public data class PlaybackFailure(
    /** What to show the viewer. */
    val message: UiText,
    /** Whether retrying the same file could plausibly work. */
    val isRetryable: Boolean,
    /**
     * Whether the failure looks like a decoder rejecting the file.
     *
     * Direct play means an unsupported file has no server-side fallback
     * ([ADR-0004]), so the honest response is to offer another source rather
     * than to retry the same bytes and fail identically.
     */
    val suggestsAnotherSource: Boolean = false,
    /**
     * Whether the server refused the session itself, so the way on is to sign
     * in again rather than to retry or to pick another file.
     */
    val requiresSignIn: Boolean = false,
)
