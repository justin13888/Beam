import BeamCoreBindings
import Foundation
import Security

/// This device's certificate authorities, as the core asks for them during a
/// handshake: the ones Apple ships and the ones the viewer installed.
///
/// The same verdict Safari and `URLSession` give, so a server that connects
/// here also opens in the system browser and plays. Mirrors
/// `AndroidPlatformTls.kt`.
///
/// The core calls it on threads of its own, never the main one.
final class ApplePlatformTls: PlatformTls {
    private let prepare: @Sendable (SecTrust) -> Void

    /// - Parameter prepare: adjusts a trust before it is judged, so that a test
    ///   can install an authority, and fix the date, for itself alone.
    init(prepare: @escaping @Sendable (SecTrust) -> Void = { _ in }) {
        self.prepare = prepare
    }

    func verifyServer(chain: [Data], host: String) throws {
        let certificates = chain.compactMap { SecCertificateCreateWithData(nil, $0 as CFData) }
        guard !certificates.isEmpty, certificates.count == chain.count else {
            throw PlatformTlsError.Untrusted(detail: "a certificate could not be read")
        }

        var created: SecTrust?
        let status = SecTrustCreateWithCertificates(
            certificates as CFArray,
            SecPolicyCreateSSL(true, host as CFString),
            &created
        )
        guard status == errSecSuccess, let trust = created else {
            throw PlatformTlsError.Unexpected(detail: "no trust could be created (\(status))")
        }

        prepare(trust)
        var error: CFError?
        guard SecTrustEvaluateWithError(trust, &error) else {
            throw PlatformTlsError.Untrusted(
                detail: error?.localizedDescription ?? "no reason was given"
            )
        }
    }

    // This app cannot choose a client certificate yet, so no alias exists for
    // the core to ask about.

    func identity(alias: String) throws -> ClientIdentity {
        throw PlatformTlsError.IdentityUnavailable(detail: "this app holds no client certificates")
    }

    func sign(alias: String, scheme: ClientKeyScheme, message: Data) throws -> Data {
        throw PlatformTlsError.IdentityUnavailable(detail: "this app holds no client certificates")
    }
}
