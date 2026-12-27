import BeamFFI
import Foundation

/// Pulls samples from one extractor and hands them out per track.
///
/// Two renderers ask for data independently -- `AVSampleBufferVideoRenderer`
/// and `AVSampleBufferAudioRenderer` each drive their own
/// `requestMediaDataWhenReady` loop -- but there is only one extractor and it
/// yields whatever comes next in the file, in whatever order the muxer
/// interleaved it. So a read for video routinely produces an audio sample and
/// the other way round, and the sample that arrived for the wrong caller must
/// not be dropped.
///
/// This holds one queue per track and reads ahead until the requested track
/// has something. The read-ahead is bounded: a badly interleaved file (a whole
/// audio track written after the video) would otherwise pull the entire
/// remainder into memory looking for one video frame.
///
/// Reads block on the network, so everything that can read -- ``next(track:)``,
/// ``seek(to:selecting:)`` -- is for the one demux queue. The lock covers what
/// has been read and never a read itself, which is what lets the main actor
/// ask ``buffered(track:)`` and ``progress`` while the network is slow.
final class DemuxPump: @unchecked Sendable {
    /// What a renderer asking for a sample gets.
    enum Answer {
        /// The next sample.
        case sample(EncodedSample)
        /// Nothing yet: other tracks have to be drained first.
        case starved
        /// Nothing more until a seek: the end, or a failure.
        case exhausted
    }

    /// How far the renderers have been fed.
    struct Progress {
        /// The latest moment any fed sample covers, or `nil` with none fed.
        var fedThrough: Double?
        /// The latest moment a fed video sample covers.
        var videoFedThrough: Double?
        /// Whether the video renderer has all it can be given for now: it
        /// will hold no more, or other tracks have to be drained first.
        var isVideoSatisfied = false
        /// Whether the file has been read to its end.
        var hasReachedEnd = false
        /// Why reading stopped, if it failed.
        var failure: PlaybackFailure?

        /// Whether reading more could put anything in the renderers.
        var canFeedMore: Bool { !hasReachedEnd && failure == nil }

        /// Whether the clock may run at `position`.
        ///
        /// A synchronizer does not wait for its renderers: left alone, it runs
        /// on past the last frame it was fed, and the picture then skips to
        /// catch up. Starting again takes more in hand than going on does, so
        /// a slow connection does not stop on every frame.
        func allowsRunning(at position: Double, isRunning: Bool) -> Bool {
            guard canFeedMore, !isVideoSatisfied else { return true }
            let ahead = (videoFedThrough ?? position) - position
            return ahead >= (isRunning ? 0.1 : 2)
        }
    }

    /// How many samples for other tracks may be buffered before a read for one
    /// track gives up and reports starvation.
    private static let readAheadLimit = 512

    private let extractor: any MatroskaExtractorProtocol
    private let describe: (any Error) -> PlaybackFailure
    private let lock = NSLock()
    private var queues: [UInt64: [EncodedSample]] = [:]
    private var state = Progress()

    /// Read from `extractor`.
    ///
    /// - Parameter describe: says what an extractor's error was. The extractor
    ///   reports a lost connection and a corrupt file alike, and only the byte
    ///   source knows which it was.
    init(
        extractor: any MatroskaExtractorProtocol,
        describe: @escaping (any Error) -> PlaybackFailure = PlaybackFailure.from
    ) {
        self.extractor = extractor
        self.describe = describe
    }

    /// The next sample on `track`.
    ///
    /// A failed extractor is remembered, so every later call is answered the
    /// same way rather than retrying a read that cannot succeed.
    func next(track: UInt64) -> Answer {
        for _ in 0...Self.readAheadLimit {
            let waiting: Answer? = lock.withLock {
                if let queued = dequeue(track) { return .sample(queued) }
                return state.canFeedMore ? nil : .exhausted
            }
            if let waiting { return waiting }

            let read = Result { try extractor.nextSample() }
            lock.withLock {
                switch read {
                case .success(let sample?): queues[sample.track, default: []].append(sample)
                case .success(nil): state.hasReachedEnd = true
                case .failure(let error): state.failure = describe(error)
                }
            }
        }
        // Returning here pauses the renderer that asked; the other renderer
        // will drain its queue and the next request will get further.
        return .starved
    }

    /// Note that a renderer was given a sample covering up to `end`.
    func fed(through end: Double, isVideo: Bool) {
        lock.withLock {
            state.fedThrough = max(state.fedThrough ?? end, end)
            if isVideo { state.videoFedThrough = max(state.videoFedThrough ?? end, end) }
        }
    }

    /// Note whether the video renderer has all it can be given for now.
    func setVideoSatisfied(_ isSatisfied: Bool) {
        lock.withLock { state.isVideoSatisfied = isSatisfied }
    }

    /// How far the renderers have been fed.
    var progress: Progress {
        lock.withLock { state }
    }

    /// A sample already buffered for `track`, without reading ahead.
    ///
    /// Distinct from ``next(track:)`` on purpose: subtitles have no renderer
    /// asking for them, so pulling them must never drive a read. Doing so
    /// would fetch bytes ahead of what the video needs and stall the picture
    /// to fill a subtitle queue.
    ///
    /// - Returns: the next buffered sample, or `nil` when none is buffered.
    func buffered(track: UInt64) -> EncodedSample? {
        lock.withLock { dequeue(track) }
    }

    /// Seek, reading only `tracks` from there and discarding everything
    /// buffered.
    ///
    /// The buffers must go: they hold samples from before the seek, and
    /// feeding those to a renderer that has just been flushed would play a
    /// second of the old position before the new one arrived.
    ///
    /// - Returns: where it landed, at or before `seconds`; `nil` if it failed,
    ///   which `progress` explains.
    func seek(to seconds: Double, selecting tracks: [UInt64]) -> Double? {
        lock.withLock {
            queues.removeAll()
            state = Progress()
        }
        extractor.selectTracks(tracks: tracks)
        do {
            return try extractor.seek(seconds: seconds)
        } catch {
            lock.withLock { state.failure = describe(error) }
            return nil
        }
    }

    /// Call only with the lock held.
    private func dequeue(_ track: UInt64) -> EncodedSample? {
        guard var queue = queues[track], !queue.isEmpty else { return nil }
        let sample = queue.removeFirst()
        queues[track] = queue
        return sample
    }
}
