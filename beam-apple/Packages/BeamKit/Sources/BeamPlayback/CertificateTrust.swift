import BeamFFI
import Foundation
import Security

/// Evaluates a server trust challenge the way the core does.
///
/// A self-hosted server on a LAN routinely presents a self-signed certificate,
/// so "the system trust store said no" cannot be the end of the story -- but
/// nor can it be waved away. The ordering is the whole point:
///
/// 1. The system trust store is consulted first, and **its acceptance is
///    final**. A user pin is never consulted for a certificate the platform
///    already accepted.
/// 2. Only on failure is a user-accepted certificate considered, only on the
///    host it was accepted for, and only by the core's own rule
///    (`pinnedCertificateAccepted`): one of the accepted fingerprints, issued
///    for this host, and inside its validity window. Android's
///    `TofuTrustManager` asks the same function.
///
/// So a pin widens trust for exactly one certificate on one host. It cannot
/// reject a publicly valid one, it never generalises, and it ends when the
/// certificate does.
public struct CertificateTrustEvaluator: Sendable {
    private let trustedFingerprints: [String]
    private let pinnedHost: String
    private let now: @Sendable () -> Date

    /// Build an evaluator for one host.
    ///
    /// - Parameters:
    ///   - trustedFingerprints: whole-certificate SHA-256 digests, as the core
    ///     stores them.
    ///   - pinnedHost: the host those digests apply to.
    ///   - now: the time a certificate must be valid at.
    public init(
        trustedFingerprints: [String],
        pinnedHost: String,
        now: @escaping @Sendable () -> Date = { Date() }
    ) {
        self.trustedFingerprints = trustedFingerprints
        self.pinnedHost = pinnedHost.lowercased()
        self.now = now
    }

    /// Decide a server-trust challenge.
    ///
    /// - Returns: the credential to use, or `nil` to let the challenge fail.
    public func evaluate(_ challenge: URLAuthenticationChallenge) -> URLCredential? {
        guard
            challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
            let trust = challenge.protectionSpace.serverTrust
        else {
            return nil
        }

        // The platform first, and its acceptance is final.
        var error: CFError?
        if SecTrustEvaluateWithError(trust, &error) {
            return URLCredential(trust: trust)
        }

        guard let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate],
            let leaf = chain.first,
            accepts(
                leaf: SecCertificateCopyData(leaf) as Data,
                from: challenge.protectionSpace.host
            )
        else {
            return nil
        }
        return URLCredential(trust: trust)
    }

    /// Whether the viewer's own decision admits `leaf`, in DER, from `host`,
    /// once the platform has refused it.
    ///
    /// The host is compared here because the core is not told which server the
    /// fingerprints belong to: without it, a certificate accepted for one
    /// server would authenticate any other it also names.
    func accepts(leaf: Data, from host: String) -> Bool {
        host.lowercased() == pinnedHost
            && pinnedCertificateAccepted(
                der: leaf,
                host: host,
                trustedFingerprints: trustedFingerprints,
                nowUnix: Int64(now().timeIntervalSince1970)
            )
    }
}

/// A `URLSession` delegate that applies a ``CertificateTrustEvaluator``.
///
/// Shared by the sample-buffer engine's byte source and by downloads, so all
/// three paths -- API, playback and download -- make the same trust decision.
/// A mismatch there does not surface as an authentication error; it surfaces
/// as media that appears corrupt, which is why the core hands the same
/// fingerprints to every one of them.
public final class TrustingSessionDelegate: NSObject, URLSessionDelegate, URLSessionTaskDelegate,
    @unchecked Sendable
{
    private let evaluator: CertificateTrustEvaluator

    /// Wrap an evaluator.
    public init(evaluator: CertificateTrustEvaluator) {
        self.evaluator = evaluator
    }

    public func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard let credential = evaluator.evaluate(challenge) else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        completionHandler(.useCredential, credential)
    }
}
