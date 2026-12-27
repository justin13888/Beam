import Foundation

/// What an engine is doing, worked out from what it observes.
///
/// Both engines report the same few facts -- the clock is running, the clock is
/// waiting, a seek began -- and this decides what they mean, so "stalled" is
/// the same thing whichever container is playing. The distinction that matters
/// is between a wait playback asked for (opening a file, resuming, seeking) and
/// one that happened to it, which is the only kind that counts as a stall.
struct PlaybackActivity {
    /// How far the position may move between two observations before it was a
    /// jump rather than playback.
    static let jump = 2.0

    private enum Phase: Equatable {
        case idle
        case loading
        case ready
        case ended
        case failed(PlaybackFailure)
    }

    private var phase = Phase.idle
    private var seeks = 0
    private var position = 0.0
    /// Why the clock would be waiting, if it is; `nil` once it has moved.
    private var expectedWait: BufferingReason? = .startup

    /// Whether the viewer wants it to play.
    private(set) var wantsToPlay = false
    /// Whether the clock is running.
    private(set) var isFlowing = false
    /// Whether a frame of this item has been on screen while it played.
    private(set) var hasRenderedFirstFrame = false

    /// Whether a seek has not finished.
    var isSeeking: Bool { seeks > 0 }

    /// What to show for it.
    var status: PlaybackStatus {
        switch phase {
        case .idle: .idle
        case .loading: .loading
        case .ended: .ended
        case .failed(let failure): .failed(failure)
        case .ready where !wantsToPlay: .paused
        case .ready where isFlowing: .playing
        case .ready: .buffering(expectedWait ?? .stall)
        }
    }

    /// Another item is being opened, to start at `position`.
    mutating func load(at position: Double) {
        self = PlaybackActivity()
        self.position = position
        phase = .loading
    }

    /// The item can be played.
    mutating func becameReady() {
        if phase == .loading { phase = .ready }
    }

    /// The viewer wants it to play.
    mutating func play() {
        guard !wantsToPlay else { return }
        wantsToPlay = true
        expectWait(.resume)
    }

    /// The viewer, or the system for them, paused it.
    mutating func pause() {
        wantsToPlay = false
        isFlowing = false
    }

    /// The clock started or stopped of its own accord.
    mutating func clock(isRunning: Bool) {
        isFlowing = isRunning
    }

    /// The position was moved on purpose.
    mutating func beginSeek(to position: Double) {
        seeks += 1
        self.position = position
        expectWait(.seek)
        if phase == .ended { phase = .ready }
    }

    /// A seek finished: the clock is at `position`, unless a later seek has
    /// already asked for somewhere else.
    mutating func endSeek(at position: Double) {
        seeks = max(0, seeks - 1)
        if seeks == 0 { self.position = position }
    }

    /// Where the clock is now.
    mutating func observe(position: Double) {
        guard !isSeeking else { return }
        let distance = position - self.position
        self.position = position
        if abs(distance) > Self.jump {
            // Moved by the system's own controls, which do not say so.
            expectWait(.seek)
        } else if isFlowing, distance > 0 {
            expectedWait = nil
        }
    }

    /// A frame is on screen.
    mutating func showedPicture() {
        if phase == .ready, isFlowing { hasRenderedFirstFrame = true }
    }

    /// It played to its end.
    mutating func end() {
        phase = .ended
        isFlowing = false
        wantsToPlay = false
    }

    /// It cannot go on.
    mutating func fail(_ failure: PlaybackFailure) {
        phase = .failed(failure)
        isFlowing = false
    }

    /// Nothing before the first frame is anything but starting.
    private mutating func expectWait(_ reason: BufferingReason) {
        expectedWait = hasRenderedFirstFrame ? reason : .startup
    }
}
