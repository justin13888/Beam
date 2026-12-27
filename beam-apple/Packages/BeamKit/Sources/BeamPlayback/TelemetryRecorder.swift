import BeamCore
import BeamFFI
import Foundation

/// Turns what the player saw into the core's playback telemetry events.
///
/// Owns the one rule that is the player's rather than the core's: which phase
/// of a file's life an observation belongs to. Until the first frame of a file
/// is on screen, a failure is a failure *to start* and a stall is part of
/// starting; after it, a stall is a rebuffer and a failure is not a start
/// failure at all. Everything else -- the vocabulary, the batching, what the
/// server's answer means -- is the core's, so this only reports. Mirrors
/// `TelemetryRecorder.kt` in `beam-android`.
///
/// Telemetry is never worth interrupting a viewer for, so a failure to record
/// or to send is swallowed: the core keeps what it could not send, and drops
/// what the server refused.
@MainActor
public final class TelemetryRecorder {
    /// How far one start has got.
    private struct Start {
        var fileId: String
        /// Whether it has been reported, as made or as failed.
        var hasBeenReported = false
        var hasShownAFrame = false
    }

    private let telemetry: any TelemetryRepository
    /// The start being played, or `nil` between files.
    private var current: Start?
    /// The start left for one that has not opened a file yet, to go back to if
    /// it never does.
    private var left: Start?
    /// The send under way, for a test to await.
    public private(set) var pendingFlush: Task<Void, Never>?

    /// Report through `telemetry`.
    public init(telemetry: any TelemetryRepository) {
        self.telemetry = telemetry
    }

    /// The viewer, or the app for them, is about to start `fileId`.
    public func begin(fileId: String) {
        // A second attempt before anything opened leaves the same file.
        left = left ?? current
        current = Start(fileId: fileId)
    }

    /// What was last begun opened nothing, and playback is back with the file
    /// before it. Not a new start of that file, which goes on where it was.
    public func returned() {
        guard let left else { return }
        current = left
        self.left = nil
    }

    /// A part of the source is being opened, whether its first or a later one.
    ///
    /// Not a new start: the viewer pressed play once. Later stalls are counted
    /// against the file that is playing.
    public func partChanged(fileId: String) {
        left = nil
        current?.fileId = fileId
    }

    /// The first frame is on screen.
    public func firstFrame(audioTrackIndex: UInt32?) {
        guard let start = current, !start.hasBeenReported else { return }
        current?.hasBeenReported = true
        current?.hasShownAFrame = true
        record {
            try telemetry.recordStart(fileId: start.fileId, audioTrackIndex: audioTrackIndex)
        }
    }

    /// Playback failed. Reported only before the first frame: a failure
    /// mid-film is not a failure to start, and the server has no other kind.
    public func failed(_ failure: PlaybackFailure, audioTrackIndex: UInt32?) {
        guard let start = current, !start.hasBeenReported else { return }
        current?.hasBeenReported = true
        record {
            try telemetry.recordStartFailure(
                fileId: start.fileId,
                cause: failure.isConnectionLoss ? .network : .other,
                audioTrackIndex: audioTrackIndex
            )
        }
    }

    /// A stall of `milliseconds` ended.
    public func stalled(milliseconds: UInt64) {
        guard let current, current.hasShownAFrame, milliseconds > 0 else { return }
        record {
            try telemetry.recordRebuffer(fileId: current.fileId, durationMs: milliseconds)
        }
    }

    /// Playback is moving to another source.
    public func switched(from: String, to: String, trigger: SwitchTrigger) {
        record {
            try telemetry.recordSourceSwitch(fromFileId: from, toFileId: to, trigger: trigger)
        }
    }

    /// Playback paused or went out of sight: whatever is waiting goes.
    public func flush() {
        pendingFlush = Task { [telemetry] in _ = try? await telemetry.flushTelemetry() }
    }

    /// Playback stopped: forget the file, and send what is waiting.
    public func end() {
        current = nil
        left = nil
        flush()
    }

    private func record(_ event: () throws -> UInt32) {
        guard let waiting = try? event() else { return }
        // A request's worth waiting is sent now rather than at the next pause,
        // which on a long film may be hours away.
        if waiting >= telemetryMaxEventsPerRequest() { flush() }
    }
}
