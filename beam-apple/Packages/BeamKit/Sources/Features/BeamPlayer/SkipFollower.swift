import BeamFFI
import BeamModel

/// Tells the core's `SkipMonitor` where playback is, and how it got there.
///
/// A seek can come from the lock screen or a headset as well as from this
/// screen, so it is told from the positions themselves: playback moves forward
/// a little at a time, and nothing else does.
@MainActor
final class SkipFollower {
    private let monitor = SkipMonitor()
    private var fileId: String?
    private var last = 0.0

    /// How far playback moves between two looks at it, at twice the speed and
    /// on a busy device.
    private static let played = -1.0...5.0

    init(_ choices: SkipPreferences) {
        monitor.setModes(
            modes: SkipModes(
                recap: choices.recap.mode,
                intro: choices.intro.mode,
                credits: choices.credits.mode,
                preview: choices.preview.mode
            )
        )
    }

    /// The skip to offer, or to make, `position` seconds into `part`.
    func offer(in part: PlaybackPart, at position: Double, of duration: Double?) -> SkipOffer? {
        if part.fileId != fileId {
            fileId = part.fileId
            // From its start: a file that opens on its titles was not sought to.
            last = 0
            monitor.load(markers: part.markers)
        }
        let moved = position - last
        last = position
        return monitor.offer(
            positionMs: Int64(max(0, position) * 1000),
            durationMs: duration.map { Int64($0 * 1000) },
            isSeek: !Self.played.contains(moved)
        )
    }
}

extension SkipChoice {
    fileprivate var mode: SkipMode {
        switch self {
        case .button: .button
        case .automatic: .automatic
        case .nothing: .off
        }
    }
}
