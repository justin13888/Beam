import BeamFFI
import Foundation
import Testing

@testable import BeamPlayback

/// What an engine's observations amount to, whichever engine makes them.
@Suite("Playback activity")
struct PlaybackActivityTests {
    /// An item playing at `position`, with its first frame shown.
    private func playing(at position: Double = 100) -> PlaybackActivity {
        var activity = PlaybackActivity()
        activity.load(at: position - 1)
        activity.becameReady()
        activity.play()
        activity.clock(isRunning: true)
        activity.observe(position: position)
        activity.showedPicture()
        return activity
    }

    @Test("everything up to the first frame is starting")
    func startupIsNotAStall() {
        var activity = PlaybackActivity()
        activity.load(at: 0)
        activity.play()
        #expect(activity.status == .loading)

        activity.becameReady()
        #expect(activity.status == .buffering(.startup))

        activity.showedPicture()
        #expect(!activity.hasRenderedFirstFrame, "a picture that is not moving has not started")

        activity.clock(isRunning: true)
        activity.showedPicture()
        #expect(activity.status == .playing)
        #expect(activity.hasRenderedFirstFrame)
    }

    @Test("a clock that stops by itself mid-play is a stall")
    func waitingMidPlayIsAStall() {
        var activity = playing()
        activity.clock(isRunning: false)
        #expect(activity.status == .buffering(.stall))

        activity.clock(isRunning: true)
        #expect(activity.status == .playing)
    }

    @Test("a wait after a seek is the seek's, until playback has moved on")
    func seekingIsNotAStall() {
        var activity = playing(at: 100)
        activity.beginSeek(to: 900)
        activity.clock(isRunning: false)
        // The old clock's last word, which arrives after the seek was asked for.
        activity.observe(position: 100.2)
        activity.endSeek(at: 900)
        #expect(activity.status == .buffering(.seek))

        activity.clock(isRunning: true)
        activity.observe(position: 900.2)
        activity.clock(isRunning: false)
        #expect(activity.status == .buffering(.stall))
    }

    @Test("a wait where the system's own controls moved to is not a stall")
    func unannouncedJumpIsASeek() {
        var activity = playing(at: 100)
        activity.observe(position: 900)
        activity.clock(isRunning: false)
        #expect(activity.status == .buffering(.seek))
    }

    @Test("pausing ends a stall, and carrying on is not one")
    func pausingIsNotAStall() {
        var activity = playing()
        activity.clock(isRunning: false)
        activity.pause()
        #expect(activity.status == .paused)

        activity.play()
        #expect(activity.status == .buffering(.resume))
    }

    @Test("a seek leaves the end, and a failure stays until another item is opened")
    func endsAndFailures() {
        var activity = playing()
        activity.end()
        #expect(activity.status == .ended)
        activity.beginSeek(to: 0)
        activity.endSeek(at: 0)
        #expect(activity.status == .paused)

        let failure = PlaybackFailure(message: "gone")
        activity.fail(failure)
        activity.play()
        activity.clock(isRunning: true)
        #expect(activity.status == .failed(failure))
        activity.load(at: 0)
        #expect(activity.status == .loading)
    }

    // MARK: - Failures

    @Test("a lost connection is told from a file that will not play, however deep it is")
    func connectionLossIsRecognised() {
        let lost = URLError(.networkConnectionLost)
        let wrapped = NSError(
            domain: "AVFoundationErrorDomain",
            code: -11800,
            userInfo: [NSUnderlyingErrorKey: lost as NSError]
        )
        #expect(PlaybackFailure.from(lost).isConnectionLoss)
        #expect(PlaybackFailure.from(wrapped).isConnectionLoss)
        #expect(!PlaybackFailure.from(URLError(.badServerResponse)).isConnectionLoss)
        #expect(!PlaybackFailure.from(NSError(domain: "other", code: -1005)).isConnectionLoss)
    }

    @Test(
        "what the system's loader says of a read is told apart",
        arguments: [
            (URLError.Code.timedOut, ReadFailure.noAnswer), (.badServerResponse, .serverError),
            (.userAuthenticationRequired, .refused), (.fileDoesNotExist, .missing),
            (.cannotDecodeContentData, nil),
        ] as [(URLError.Code, ReadFailure?)])
    func readFailuresAreToldApart(code: URLError.Code, failure: ReadFailure?) {
        #expect(PlaybackFailure.from(URLError(code)).readFailure == failure)
    }
}

/// How the renderers are fed from a file whose tracks are interleaved.
@Suite("Demux pump")
struct DemuxPumpTests {
    private struct Unreadable: Error {}

    private func sample(_ track: UInt64, at seconds: Double) -> EncodedSample {
        EncodedSample(
            track: track,
            data: Data(),
            ptsSeconds: seconds,
            durationSeconds: nil,
            isKeyframe: true
        )
    }

    private func times(_ answers: [DemuxPump.Answer]) -> [Double?] {
        answers.map { if case .sample(let sample) = $0 { sample.ptsSeconds } else { nil } }
    }

    @Test("each track gets its own samples, whoever read them")
    func samplesReachTheirTrack() {
        let pump = DemuxPump(
            extractor: ScriptedExtractor([
                sample(1, at: 0), sample(2, at: 0.1), sample(2, at: 0.2), sample(1, at: 0.3),
            ])
        )

        #expect(times([pump.next(track: 1), pump.next(track: 1)]) == [0, 0.3])
        #expect(times([pump.next(track: 2), pump.next(track: 2)]) == [0.1, 0.2])
        #expect(pump.progress.canFeedMore)
        #expect(times([pump.next(track: 1)]) == [nil])
        #expect(pump.progress.hasReachedEnd)
    }

    @Test("a read that fails is said, after what was read before it")
    func failureIsKept() {
        let failure = PlaybackFailure(message: "lost", isConnectionLoss: true)
        let pump = DemuxPump(
            extractor: ScriptedExtractor([sample(1, at: 0), sample(2, at: 0)], then: Unreadable()),
            describe: { _ in failure }
        )

        #expect(times([pump.next(track: 1), pump.next(track: 1)]) == [0, nil])
        #expect(pump.progress.failure == failure)
        #expect(times([pump.next(track: 2)]) == [0], "what was read was thrown away")

        #expect(pump.seek(to: 0, selecting: [1]) == 0)
        #expect(pump.progress.failure == nil)
    }

    @Test("the clock waits for a picture it has not been fed, and not for one it never will be")
    func clockWaitsForData() {
        let pump = DemuxPump(extractor: ScriptedExtractor([]))
        #expect(!pump.progress.allowsRunning(at: 10, isRunning: false))

        pump.fed(through: 11, isVideo: true)
        #expect(!pump.progress.allowsRunning(at: 10, isRunning: false))
        #expect(pump.progress.allowsRunning(at: 10, isRunning: true))
        #expect(!pump.progress.allowsRunning(at: 11, isRunning: true))

        pump.fed(through: 12, isVideo: true)
        #expect(pump.progress.allowsRunning(at: 10, isRunning: false))

        // A renderer that will take no more, or a file with no more in it.
        pump.setVideoSatisfied(true)
        #expect(pump.progress.allowsRunning(at: 12, isRunning: false))
        pump.setVideoSatisfied(false)
        #expect(!pump.progress.allowsRunning(at: 12, isRunning: false))
        _ = pump.next(track: 1)
        #expect(pump.progress.allowsRunning(at: 12, isRunning: false))
    }
}

/// An extractor that yields what it was given.
private final class ScriptedExtractor: MatroskaExtractorProtocol, @unchecked Sendable {
    private var samples: [EncodedSample]
    private let failure: (any Error)?

    init(_ samples: [EncodedSample], then failure: (any Error)? = nil) {
        self.samples = samples
        self.failure = failure
    }

    func durationSeconds() -> Double? { nil }
    func tracks() -> [ExtractorTrack] { [] }
    func selectTracks(tracks: [UInt64]) {}
    func seek(seconds: Double) throws -> Double { seconds }

    func nextSample() throws -> EncodedSample? {
        if !samples.isEmpty { return samples.removeFirst() }
        if let failure { throw failure }
        return nil
    }
}
