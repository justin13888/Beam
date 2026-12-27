import Foundation
import Testing

@testable import BeamPlayback

/// Which certificates a viewer's own decision admits, once the platform has
/// refused them.
///
/// A real certificate, generated with `openssl req -x509`, judged by the core
/// that is linked into the app: nothing here is a copy of its rule.
@Suite("Certificate trust")
struct CertificateTrustTests {
    /// A self-signed certificate for `beam.invalid`, DER, base64.
    ///
    /// Regenerate with:
    ///
    ///     openssl req -x509 -newkey rsa:2048 -keyout k.pem -out c.pem \
    ///         -days 3650 -nodes -subj "/CN=beam.invalid" \
    ///         -addext "subjectAltName=DNS:beam.invalid"
    ///     openssl x509 -in c.pem -outform DER -out c.der
    ///     base64 -i c.der | tr -d '\n'
    ///
    /// and take the expected digest from
    /// `openssl x509 -in c.pem -noout -fingerprint -sha256`.
    static let certificateDER =
        "MIIDKDCCAhCgAwIBAgIUIfY3qdyvLJYqh30NFM1EaiqghcgwDQYJKoZIhvcNAQELBQAwFzEVMBMGA1UEAwwMYmVhbS5pbnZhbGlkMB4XDTI2MDgzMTA4NTQwNVoXDTM2MDgyODA4NTQwNVowFzEVMBMGA1UEAwwMYmVhbS5pbnZhbGlkMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA3X5eu0UAQzExnJKr49+SdVmUqutFzRskhcPb/wClTADariJZxk46QFv2xooZEPDck62ZE8maGZ4qkIXceKqKtylt9Wcnr/TmtZgEaXcsAVloxcrKmLE8oCats7hl6cop+1FjpwepNwK0OK5jrYnP7zRKKUwk3mtz6srW/k6OG9HVGXMFY/z7G5wJmyZqd855asWxZwEb4uELD9cCSgyJEqz8WRXhXZBgCgFdCk6XL10Ckq/3K9RCNmnZaud4CpclBciqL505cM76oq73tzkAAPM7mDDa+CvEAfjeA/Ib1UcfbwhfhLGT5xB6kfaR67skHuE97nsW0t4iUleQtV8QqQIDAQABo2wwajAdBgNVHQ4EFgQUvdedaslMH+pwomAMwfGs+TdOwmUwHwYDVR0jBBgwFoAUvdedaslMH+pwomAMwfGs+TdOwmUwDwYDVR0TAQH/BAUwAwEB/zAXBgNVHREEEDAOggxiZWFtLmludmFsaWQwDQYJKoZIhvcNAQELBQADggEBAIUdasi/gvHP1b5QBsbB4KGtpDG+PqNpmiEcHKSiHkMyGEWvJWqUKxzFaYBoAZNUsNpMeQrfpXpl1l1gkDPlTPBZgROGy7TP138qzGJ87ajVSTKM9NQa3nSitWjnN0y0mVtv6mtXVAWSgo80UOFNgEGM32x4lRkXpH1UI68bps2dKxklx8LzAfE4DtoCR9Vi0YLPKnV4O/wk7rESsc1SzqNj8Oy1DLd0bXIC1OPiY5t6u0fL7zrCegn1t0174yR2WQKStjw6dY7A+UMfx4GbvvUzxENyadS4gVi/VoA0TE+p3WPXSZyKYwk1F9axaWnDdQFGqjHeRD8MrKeQh3tF9lw="

    /// What `openssl x509 -fingerprint -sha256` prints for that certificate.
    static let opensslFingerprint =
        "4C:B9:B8:C7:C7:18:06:27:89:5C:39:28:4B:A8:80:66:D1:93:DA:2F:0B:E2:0C:5F:61:EB:DB:98:D3:E9:DE:17"

    /// 2027-01-15, inside the certificate's window.
    private static let whileValid = Date(timeIntervalSince1970: 1_800_000_000)
    /// 2026-01-01, before that window opens.
    private static let beforeValid = Date(timeIntervalSince1970: 1_767_225_600)
    /// 2037-01-01, after it has closed.
    private static let afterExpiry = Date(timeIntervalSince1970: 2_114_380_800)

    /// Whether the certificate is accepted from `presenter` at `date`, by a
    /// viewer who accepted `fingerprints` for `host`.
    private func accepted(
        fingerprints: [String] = [opensslFingerprint],
        for host: String = "beam.invalid",
        from presenter: String = "beam.invalid",
        at date: Date = whileValid
    ) throws -> Bool {
        let der = try #require(Data(base64Encoded: Self.certificateDER))
        return CertificateTrustEvaluator(
            trustedFingerprints: fingerprints,
            pinnedHost: host,
            now: { date }
        )
        .accepts(leaf: der, from: presenter)
    }

    @Test("the certificate the viewer accepted is admitted from its own server")
    func matchingCertificateIsAdmitted() throws {
        #expect(try accepted())
        #expect(try accepted(for: "Beam.Invalid", from: "BEAM.invalid"))
    }

    @Test("an accepted certificate is refused outside its validity window")
    func expiredCertificateIsRefused() throws {
        // The platform refuses it for being expired, and the viewer's pin must
        // not bring it back: the core refuses it on every other connection.
        #expect(try !accepted(at: Self.afterExpiry))
        #expect(try !accepted(at: Self.beforeValid))
    }

    @Test("an accepted certificate is refused from any other host")
    func wrongHostIsRefused() throws {
        // Accepted for one server, presented by another.
        #expect(try !accepted(from: "elsewhere.invalid"))
        // Accepted for a server the certificate does name, by a pin that is
        // for a different one.
        #expect(try !accepted(for: "elsewhere.invalid"))
        // Presented by the very host it was accepted for, which it does not
        // name.
        #expect(try !accepted(for: "elsewhere.invalid", from: "elsewhere.invalid"))
    }

    @Test("a certificate the viewer never accepted is refused")
    func unknownCertificateIsRefused() throws {
        let another = Self.opensslFingerprint.replacing("4C:B9", with: "4C:B8")
        #expect(try !accepted(fingerprints: []))
        #expect(try !accepted(fingerprints: [another]))
    }

    @Test("bytes that are not a certificate are refused")
    func unreadableCertificateIsRefused() {
        let evaluator = CertificateTrustEvaluator(
            trustedFingerprints: [Self.opensslFingerprint],
            pinnedHost: "beam.invalid",
            now: { Self.whileValid }
        )
        #expect(!evaluator.accepts(leaf: Data("not a certificate".utf8), from: "beam.invalid"))
    }
}
