import BeamFFI
import Foundation

/// Reads the subtitle files that sit beside a media file.
public enum SubtitleFile {
    /// Whether a file in the format FFmpeg calls `codec` can be drawn as it is
    /// stored, without the server's conversion.
    public static func isReadable(codec: String) -> Bool {
        ["subrip", "srt", "webvtt"].contains(codec.lowercased())
    }

    /// Every cue of the file at `url`: one on this device as it was stored, or
    /// one on the server, with the credential and trust of the plan that
    /// offered it.
    public static func cues(at url: URL, for plan: PlaybackPlan) async throws -> [SubtitleCue] {
        try await cues(at: url, for: plan, over: .ephemeral)
    }

    /// The same over a given configuration, which a test can answer itself.
    static func cues(
        at url: URL,
        for plan: PlaybackPlan,
        over configuration: URLSessionConfiguration
    ) async throws -> [SubtitleCue] {
        if url.isFileURL {
            let cues = try SubtitleCue.cues(inFile: storedText(of: Data(contentsOf: url)))
            guard !cues.isEmpty else { throw CocoaError(.fileReadCorruptFile) }
            return cues
        }

        var request = URLRequest(url: url)
        for (name, value) in plan.headers {
            request.setValue(value, forHTTPHeaderField: name)
        }
        configuration.httpShouldSetCookies = false
        let session = URLSession(
            configuration: configuration,
            delegate: TrustingSessionDelegate(
                evaluator: CertificateTrustEvaluator(
                    trustedFingerprints: plan.trustedFingerprints,
                    pinnedHost: plan.pinnedHost
                )
            ),
            delegateQueue: nil
        )
        defer { session.finishTasksAndInvalidate() }

        let (data, response) = try await session.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            throw URLError(.badServerResponse)
        }
        return SubtitleCue.cues(inFile: String(decoding: data, as: UTF8.self))
    }

    /// The text of a file as it was stored, which the server has not brought
    /// to UTF-8 or cleaned of styling: UTF-16 where it is marked so, UTF-8
    /// where it is valid, and otherwise Windows-1252, as the server reads it.
    private static func storedText(of data: Data) -> String {
        let text: String?
        if data.starts(with: [0xFF, 0xFE]) || data.starts(with: [0xFE, 0xFF]) {
            text = String(data: data, encoding: .utf16)
        } else {
            let isMarked = data.starts(with: [0xEF, 0xBB, 0xBF])
            let unmarked = isMarked ? data.dropFirst(3) : data
            text =
                String(data: unmarked, encoding: .utf8)
                ?? String(data: unmarked, encoding: .windowsCP1252)
        }
        // ASS override blocks, which SubRip files borrow to place a line.
        return (text ?? String(decoding: data, as: UTF8.self))
            .replacingOccurrences(of: #"\{\\[^}]*\}"#, with: "", options: .regularExpression)
    }
}
