import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamPlayback

/// Fetching a subtitle file with what the plan that offers it carries.
@Suite("Subtitle file")
struct SubtitleFileTests {
    private static let address = URL(string: "https://beam.invalid/v1/files/file-1/subtitles/s")!

    private var configuration: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [SignedInServer.self]
        return configuration
    }

    @Test("the plan's session is presented, and the file's cues come back")
    func sessionIsPresented() async throws {
        let cues = try await SubtitleFile.cues(
            at: Self.address,
            for: Fixtures.plan(parts: []),
            over: configuration
        )

        #expect(cues.map(\.text) == ["Hello"])
    }

    @Test("a refusal is a failure, not a file without cues")
    func refusalFails() async {
        var plan = Fixtures.plan(parts: [])
        plan.headers = [:]

        await #expect(throws: URLError.self) {
            try await SubtitleFile.cues(at: Self.address, for: plan, over: configuration)
        }
    }

    @Test(
        "a downloaded file is read as it was stored, whatever its encoding",
        arguments: [String.Encoding.utf8, .utf16, .windowsCP1252])
    func downloadedFileIsRead(encoding: String.Encoding) async throws {
        let stored = "1\r\n00:00:01,000 --> 00:00:02,000\r\n{\\an8}<i>Caf\u{e9}</i>\r\n"
        let file = try written(try #require(stored.data(using: encoding)))
        defer { try? FileManager.default.removeItem(at: file) }

        let cues = try await SubtitleFile.cues(at: file, for: Fixtures.plan(parts: []))

        #expect(cues == [SubtitleCue(start: 1, end: 2, text: "Caf\u{e9}")])
    }

    @Test("a downloaded file with nothing to show is a failure")
    func emptyDownloadFails() async throws {
        let file = try written(Data("not subtitles".utf8))
        defer { try? FileManager.default.removeItem(at: file) }

        await #expect(throws: CocoaError.self) {
            try await SubtitleFile.cues(at: file, for: Fixtures.plan(parts: []))
        }
    }

    private func written(_ data: Data) throws -> URL {
        let file = FileManager.default.temporaryDirectory
            .appending(path: "beam-subtitles-\(UUID().uuidString)")
        try data.write(to: file)
        return file
    }
}

/// Serves a subtitle file to the session `Fixtures.plan` carries, and refuses
/// any other with a body that would parse just as well.
private final class SignedInServer: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let isSignedIn = request.value(forHTTPHeaderField: "Cookie") == "beam_session=opaque"
        guard let url = request.url,
            let response = HTTPURLResponse(
                url: url,
                statusCode: isSignedIn ? 200 : 401,
                httpVersion: "HTTP/1.1",
                headerFields: nil
            )
        else { return }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(
            self,
            didLoad: Data("1\n00:00:01,000 --> 00:00:02,000\nHello\n".utf8)
        )
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
