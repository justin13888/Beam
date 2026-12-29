package dev.beam.android.core.ffi.repository

import uniffi.beam_client_core.StartFailureCause
import uniffi.beam_client_core.SwitchTrigger
import uniffi.beam_client_core.TelemetryClientKind
import uniffi.beam_client_core.TelemetryFlush

/**
 * Playback telemetry: what started, what failed to start, what stalled, and
 * what switched source.
 *
 * The vocabulary, the batching and what each server answer means are the
 * core's; this side reports what the player saw. Every `record` call is local
 * and cheap -- nothing leaves the device until [flush] -- and answers how many
 * events are waiting, so the player can flush once a request's worth has built
 * up. Off by default on the server: once it answers that telemetry is off,
 * every call here is a no-op for the rest of the session.
 */
public interface TelemetryRepository {
    /** Which kind of client this is, for every report. Set once. */
    public fun setClientKind(kind: TelemetryClientKind)

    /** A playback's first frame is on screen. */
    public fun recordStart(
        fileId: String,
        audioTrackIndex: UInt?,
    ): UInt

    /** A playback failed before its first frame. */
    public fun recordStartFailure(
        fileId: String,
        cause: StartFailureCause,
        audioTrackIndex: UInt?,
    ): UInt

    /** Playback stalled mid-stream, after its first frame, for [durationMs]. */
    public fun recordRebuffer(
        fileId: String,
        durationMs: ULong,
    ): UInt

    /** Playback moved from one file of a title to another. */
    public fun recordSourceSwitch(
        fromFileId: String,
        toFileId: String,
        trigger: SwitchTrigger,
    ): UInt

    /** Report everything waiting. */
    public suspend fun flush(): TelemetryFlush
}
