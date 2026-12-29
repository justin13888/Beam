package dev.beam.android.core.media.player

import uniffi.beam_client_core.ReportedStall
import uniffi.beam_client_core.StopCause

/**
 * How playback of the title has gone on this device so far, for a viewer to
 * report. Like [PlaybackStats], it says nothing of who watches, what, or from where.
 */
public data class PlaybackHistory(
    /** From asking for playback to the first picture; null before there is one. */
    val firstPictureMs: Long? = null,
    /** Every time it stopped for want of data. */
    val stalls: List<ReportedStall> = emptyList(),
    /** Failed reads tried again. */
    val retries: Int = 0,
    /** Why it stopped for good, where the connection was why. */
    val stopped: StopCause? = null,
)
