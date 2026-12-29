import BeamFFI
import Foundation

/// Fetches the small files the server keeps beside a media file: subtitles,
/// and the sheets scrub previews are cut from.
public enum ServerFile {
    /// The whole of the file at `url`, with the credential and trust of the
    /// plan that offered it.
    public static func data(at url: URL, for plan: PlaybackPlan) async throws -> Data {
        try await data(at: url, for: plan, over: .ephemeral)
    }

    /// The same over a given configuration, which a test can answer itself.
    static func data(
        at url: URL,
        for plan: PlaybackPlan,
        over configuration: URLSessionConfiguration
    ) async throws -> Data {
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
        return data
    }
}
