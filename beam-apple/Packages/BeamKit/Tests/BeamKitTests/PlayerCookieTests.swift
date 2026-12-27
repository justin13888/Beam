import AVFoundation
import Foundation
import Testing

@testable import BeamPlayback

/// How the session cookie the core presents reaches AVFoundation's loader.
///
/// The core presents `__Host-beam_session` (ADR-0023). A cookie store that
/// enforces the `__Host-` prefix drops a cookie that is not `Secure` or that
/// names a domain, and the stream then answers 401 on every server. Over
/// plain HTTP no cookie can be `Secure`, and the scheme does not say which
/// name the server accepts, so the engine presents both.
@Suite("Player session cookie")
@MainActor
struct PlayerCookieTests {
    @Test("over HTTPS the prefixed cookie meets the prefix's rules")
    func httpsKeepsThePrefixAndIsSecure() throws {
        let url = try #require(URL(string: "https://beam.example/api/v1/stream/abc"))
        let cookies = AVPlayerEngine.cookies(from: "__Host-beam_session=opaque", url: url)

        let cookie = try #require(cookies.first)
        #expect(cookies.count == 1)
        #expect(cookie.name == "__Host-beam_session")
        #expect(cookie.value == "opaque")
        #expect(cookie.isSecure)
        #expect(cookie.path == "/")
        #expect(cookie.domain == "beam.example")
    }

    /// A server reached over LAN HTTP may still sit behind a TLS proxy for
    /// everyone else, with `cookie_secure` on: it refuses `beam_session`
    /// and reads only `__Host-beam_session`. One without it reads either.
    @Test("over plain HTTP the session goes out under both names")
    func plainHttpPresentsBothNames() throws {
        let url = try #require(URL(string: "http://192.168.1.20:8000/api/v1/stream/abc"))
        let cookies = AVPlayerEngine.cookies(from: "__Host-beam_session=opaque", url: url)

        #expect(cookies.map(\.name) == ["beam_session", "__Host-beam_session"])
        #expect(cookies.allSatisfy { $0.value == "opaque" })
        #expect(cookies.allSatisfy { !$0.isSecure })
        #expect(cookies.allSatisfy { $0.path == "/" })
    }

    @Test("an unprefixed cookie passes through unchanged")
    func unprefixedCookieIsUnchanged() throws {
        let url = try #require(URL(string: "https://beam.example/api/v1/stream/abc"))
        let cookies = AVPlayerEngine.cookies(from: "other=1; beam_session=x", url: url)

        #expect(cookies.map(\.name) == ["other", "beam_session"])
        #expect(cookies.allSatisfy { !$0.isSecure })
    }

    @Test("malformed pairs and a bare prefix yield no cookie")
    func malformedPairsAreSkipped() throws {
        let url = try #require(URL(string: "http://beam.local/api/v1/stream/abc"))
        #expect(AVPlayerEngine.cookies(from: "noequals; =v; k=; __Host-=v", url: url).isEmpty)
    }

    @Test("the loader is given the cookie by its public option, and nothing else")
    func onlyCookiesReachTheLoader() throws {
        let url = try #require(URL(string: "https://beam.example/v1/files/abc/stream"))

        let options = AVPlayerEngine.assetOptions(
            headers: ["cookie": "__Host-beam_session=opaque", "X-Other": "1"],
            url: url
        )

        #expect(Array(options.keys) == [AVURLAssetHTTPCookiesKey])
        let cookies = try #require(options[AVURLAssetHTTPCookiesKey] as? [HTTPCookie])
        #expect(cookies.map(\.name) == ["__Host-beam_session"])
        #expect(AVPlayerEngine.assetOptions(headers: [:], url: url).isEmpty)
    }
}
