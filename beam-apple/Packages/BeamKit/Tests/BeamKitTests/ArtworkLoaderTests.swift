import BeamTesting
import Foundation
import Testing

@testable import BeamAppShell

/// Which session artwork is requested with.
@Suite("Artwork loader")
struct ArtworkLoaderTests {
    private let playback = FakePlaybackRepository()

    /// The cookie `loader` sends when it asks for an image.
    private func cookieSent(by loader: AuthenticatedArtworkLoader) async throws -> String {
        let url = try #require(URL(string: "https://beam.invalid/v1/artwork/poster"))
        let body = try #require(await loader.data(for: url))
        return String(decoding: body, as: UTF8.self)
    }

    @Test("Signing in again to the same server sends the new session's cookie")
    func newSessionReplacesTheOldCookie() async throws {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [CookieEchoURLProtocol.self]
        let loader = AuthenticatedArtworkLoader(
            playback: playback,
            sessionConfiguration: configuration
        )

        playback.setSession(cookie: "beam_session=first")
        #expect(try await cookieSent(by: loader) == "beam_session=first")

        playback.setSession(cookie: "beam_session=second")
        #expect(try await cookieSent(by: loader) == "beam_session=second")
    }
}

/// Answers every request with the `Cookie` header it carried.
private final class CookieEchoURLProtocol: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url,
            let response = HTTPURLResponse(
                url: url,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: nil
            )
        else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        let cookie = request.value(forHTTPHeaderField: "Cookie") ?? ""
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(cookie.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
