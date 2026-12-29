import BeamModel
import Foundation
import Testing

@testable import BeamPlayback

/// What the engine announces, as far as that can be seen without media.
@MainActor
@Suite("AVPlayer engine")
struct AVPlayerEngineTests {
    @Test("the clock moving is announced on its own, with nothing else to say")
    func ticksAreAnnounced() {
        let engine = AVPlayerEngine()
        var positions: [Double] = []
        engine.onSnapshotChange = { positions.append($0.position) }

        engine.observe(time: 0.25)
        engine.observe(time: 0.5)
        engine.observe(time: 0.5)
        engine.observe(time: .nan)

        #expect(positions == [0.25, 0.5])
    }

    @Test("no television is handed an item that holds the session")
    func sessionStaysOnThisDevice() async throws {
        let engine = AVPlayerEngine()
        let request = PlaybackRequest(fileId: "file-1", title: "The Third Man")
        let address = try #require(URL(string: "https://beam.invalid/v1/files/file-1/stream"))
        let signedIn = PlaybackItem(
            url: address,
            headers: ["Cookie": "__Host-beam_session=opaque"],
            request: request
        )
        let granted = PlaybackItem(
            url: address.appending(queryItems: [URLQueryItem(name: "grant", value: "g")]),
            request: request
        )

        try await engine.load(signedIn)
        #expect(!engine.allowsExternalPlayback)

        try await engine.load(granted)
        #expect(engine.allowsExternalPlayback)

        // A grant that could not be had again.
        try await engine.load(signedIn)
        #expect(!engine.allowsExternalPlayback)
        engine.stop()
    }
}
