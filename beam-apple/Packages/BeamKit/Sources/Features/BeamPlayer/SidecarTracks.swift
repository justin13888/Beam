import BeamFFI
import BeamPlayback
import Foundation

/// The subtitle files beside the part that is playing.
///
/// Neither engine opens these -- AVFoundation takes subtitles only from inside
/// the file it plays -- so the player fetches the chosen one and draws its cues
/// itself, the same way whichever engine is underneath.
@MainActor
final class SidecarTracks {
    /// What the subtitle menu lists for them.
    private(set) var tracks: [PlaybackTrack] = []
    /// The one showing.
    private(set) var selectedID: String?

    private var addresses: [String: URL] = [:]
    private var cues: [SubtitleCue] = []

    /// Whether `id` names one of these rather than one of the engine's.
    static func isSidecar(_ id: String) -> Bool { id.hasPrefix(prefix) }

    private static let prefix = "sidecar:"

    /// Offer `subtitles`, with none showing.
    ///
    /// - Parameter downloaded: where the subtitle file of an id is on this
    ///   device, if it is.
    func offer(
        _ subtitles: [SubtitleTrackView],
        downloaded: @MainActor (String) -> URL?
    ) {
        selectedID = nil
        cues = []
        addresses = [:]
        tracks = subtitles.enumerated().map { index, subtitle in
            let id = Self.prefix + (subtitle.sidecarId ?? String(index))
            // A downloaded file is as it was stored. The server converts every
            // text format but styled ones to WebVTT. The rest are listed and
            // disabled, as an engine's own are.
            let file =
                SubtitleFile.isReadable(codec: subtitle.codec)
                ? subtitle.sidecarId.flatMap { downloaded($0) } : nil
            addresses[id] = file ?? subtitle.webvttUrl.flatMap(URL.init(string:))
            return PlaybackTrack(
                id: id,
                label: Self.label(for: subtitle, isPlayable: addresses[id] != nil),
                languageCode: subtitle.language,
                isDefault: subtitle.isDefault,
                isPlayable: addresses[id] != nil
            )
        }
    }

    /// Choose the track `id`, or none.
    ///
    /// - Returns: where its cues are, for the caller to fetch and ``show(_:for:)``.
    func select(_ id: String?) -> URL? {
        cues = []
        selectedID = id.flatMap { addresses[$0] == nil ? nil : $0 }
        return selectedID.flatMap { addresses[$0] }
    }

    /// Show `cues`, unless another track was chosen while they were fetched.
    func show(_ cues: [SubtitleCue], for id: String) {
        if id == selectedID { self.cues = cues }
    }

    /// What to draw `seconds` into the part.
    func text(at seconds: Double) -> String? {
        cues.first { $0.contains(seconds) }?.text
    }

    /// The track's own title or its language, with "forced" and "SDH" said
    /// rather than left to flags the menu does not show.
    private static func label(for subtitle: SubtitleTrackView, isPlayable: Bool) -> String {
        let title = subtitle.title.flatMap { $0.isEmpty ? nil : $0 }
        let language = subtitle.language.map {
            Locale.current.localizedString(forLanguageCode: $0) ?? $0
        }
        return [
            title ?? language ?? "Subtitles",
            subtitle.isForced ? "Forced" : nil,
            subtitle.isHearingImpaired ? "SDH" : nil,
            isPlayable ? nil : "unsupported",
        ]
        .compactMap { $0 }
        .joined(separator: " - ")
    }
}
