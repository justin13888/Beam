import Foundation
import Testing

@testable import BeamAuth

/// Which cookie the sign-in flow is willing to lift.
///
/// The OIDC exchange redirects through the identity provider's hosts, and any
/// of them is free to set a cookie called `beam_session`. Handing one of those
/// to the core as if it were the server's would be a credential-confusion bug,
/// so the domain check is the security-relevant part of the flow rather than
/// an incidental filter.
///
/// On the main actor because `SignInCoordinator` is, through
/// `WKNavigationDelegate`. Off it the compiler only warns, and the closure
/// inside `sessionValue` traps at run time.
@MainActor
@Suite("Cookie lift")
struct CookieLiftTests {
    private func coordinator(host: String) -> SignInCoordinator {
        SignInCoordinator(host: host, onCookie: { _ in })
    }

    @Test("the server's own cookie is accepted")
    func exactHostMatches() {
        let subject = coordinator(host: "beam.example.com")

        #expect(subject.matchesHost("beam.example.com"))
        // A domain-scoped cookie is written with a leading dot.
        #expect(subject.matchesHost(".beam.example.com"))
    }

    @Test("a cookie scoped to a parent domain is accepted")
    func parentDomainMatches() {
        // `Domain=.example.com` legitimately covers `beam.example.com`, which
        // is how a server behind a shared domain sets its session cookie.
        let subject = coordinator(host: "beam.example.com")

        #expect(subject.matchesHost(".example.com"))
        #expect(subject.matchesHost("example.com"))
    }

    @Test("an unrelated host's cookie is refused")
    func unrelatedHostIsRefused() {
        let subject = coordinator(host: "beam.example.com")

        #expect(!subject.matchesHost("login.microsoftonline.com"))
        #expect(!subject.matchesHost("accounts.google.com"))
    }

    @Test("a suffix that is not a domain boundary is refused")
    func suffixIsNotEnough() {
        // "notbeam.example.com" ends with "example.com" and is a different
        // host; matching on a bare string suffix would accept
        // "evilexample.com" for "example.com" too.
        let subject = coordinator(host: "beam.example.com")

        #expect(!subject.matchesHost("m.example.com"))
        #expect(!subject.matchesHost("evilexample.com"))
    }

    @Test("the prefixed cookie an HTTPS server sets is lifted, as its value alone")
    func prefixedCookieIsLifted() {
        let value = SignInCoordinator.sessionValue(in: [
            (name: "theme", value: "dark"),
            (name: "__Host-beam_session", value: "abc"),
        ])

        #expect(value == "abc")
    }

    @Test("the plain cookie a plain-HTTP server sets is lifted")
    func plainCookieIsLifted() {
        #expect(SignInCoordinator.sessionValue(in: [(name: "beam_session", value: "abc")]) == "abc")
    }

    @Test("the prefixed cookie wins where both are present")
    func prefixedCookieWins() {
        // A sibling host can plant the plain name, never the prefixed one.
        let value = SignInCoordinator.sessionValue(in: [
            (name: "beam_session", value: "planted"),
            (name: "__Host-beam_session", value: "mine"),
        ])

        #expect(value == "mine")
    }

    @Test("an empty value is no session yet")
    func emptyValueIsIgnored() {
        let value = SignInCoordinator.sessionValue(in: [(name: "__Host-beam_session", value: "")])

        #expect(value == nil)
    }

    // MARK: - A certificate the viewer accepted

    /// Inside the fixture certificate's validity window, which ends in 2036.
    private static let now = Date(timeIntervalSince1970: 1_800_000_000)

    private func admits(
        from presenter: String,
        trusting fingerprints: [String],
        at now: Date = now
    ) throws -> Bool {
        let certificate = try #require(Data(base64Encoded: CertificateTrustTests.certificateDER))
        return SignInCoordinator(
            host: "beam.invalid",
            trustedFingerprints: fingerprints,
            onCookie: { _ in }
        )
        .admits(certificate: certificate, from: presenter, at: now)
    }

    @Test("the certificate the viewer accepted for this server is admitted")
    func pinnedCertificateIsAdmitted() throws {
        let pin = [CertificateTrustTests.opensslFingerprint]

        #expect(try admits(from: "beam.invalid", trusting: pin))
    }

    @Test("a certificate is refused without its pin, from another host, or once expired")
    func otherCertificatesAreRefused() throws {
        let pin = [CertificateTrustTests.opensslFingerprint]

        #expect(try !admits(from: "beam.invalid", trusting: []))
        #expect(try !admits(from: "login.invalid", trusting: pin))
        #expect(try !admits(from: "beam.invalid", trusting: pin, at: .distantFuture))
    }
}
