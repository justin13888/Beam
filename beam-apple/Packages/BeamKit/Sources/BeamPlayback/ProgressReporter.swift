import BeamCore
import BeamFFI
import Foundation

/// Samples playback position and hands it to the core.
///
/// Deliberately thin. The throttle, the coalescing and the durable retry queue
/// all live in `beam-client-core`'s `progress` module, so an interrupted
/// report survives a crash and behaves identically on Android. This only
/// decides *when to sample*, and forces a report at the moments where losing
/// one would be visible: a pause, a seek, the end of an item, and going away.
///
/// The interval is the core's, `progressReportIntervalSecs()`: sampling faster
/// only produces reports its throttle holds back.
@MainActor
public final class ProgressReporter {
    /// Where one file has got to.
    ///
    /// Names its file, because a film can be several: a sample taken as one
    /// part ends must not be reported against the next.
    public struct Sample: Equatable, Sendable {
        /// The file playing.
        public let fileId: String
        /// How far into it.
        public let position: Double
        /// How long it is, where that is known.
        public let duration: Double?

        /// Memberwise.
        public init(fileId: String, position: Double, duration: Double?) {
            self.fileId = fileId
            self.position = position
            self.duration = duration
        }
    }

    private let playback: any PlaybackRepository
    private let sleep: @Sendable (Duration) async throws -> Void
    private var ticker: Task<Void, Never>?

    /// Report through `playback`.
    ///
    /// - Parameter sleep: waits between samples; injected so a test can decide
    ///   when one is due.
    public init(
        playback: any PlaybackRepository,
        sleep: @escaping @Sendable (Duration) async throws -> Void = {
            try await Task.sleep(for: $0)
        }
    ) {
        self.playback = playback
        self.sleep = sleep
    }

    deinit {
        ticker?.cancel()
    }

    /// Begin sampling, unless it already has.
    ///
    /// - Parameter sample: read on each tick, rather than a value pushed in, so
    ///   the reporter always sees the current position and can never send a
    ///   stale one.
    public func start(_ sample: @escaping @MainActor () -> Sample?) {
        guard ticker == nil else { return }
        ticker = Task { [weak self, sleep] in
            while (try? await sleep(.seconds(progressReportIntervalSecs()))) != nil {
                guard !Task.isCancelled, let self else { return }
                if let sample = sample() { await self.report(sample, force: false) }
            }
        }
    }

    /// Send a report now, bypassing the throttle.
    ///
    /// Used for pause, seek, end of item and backgrounding -- the moments a
    /// dropped report is the difference between resuming where someone was and
    /// resuming up to an interval earlier.
    public func flush(_ sample: Sample) async {
        await report(sample, force: true)
    }

    /// Stop sampling.
    public func stop() {
        ticker?.cancel()
        ticker = nil
    }

    private func report(_ sample: Sample, force: Bool) async {
        guard sample.position.isFinite, sample.position >= 0 else { return }
        // A failed report is not shown to the viewer and not retried here: the
        // core has already queued it durably, and an error banner over a film
        // because a progress beacon missed would be worse than the miss.
        _ = try? await playback.reportProgress(
            fileId: sample.fileId,
            positionSeconds: sample.position,
            durationSeconds: sample.duration,
            force: force
        )
    }
}
