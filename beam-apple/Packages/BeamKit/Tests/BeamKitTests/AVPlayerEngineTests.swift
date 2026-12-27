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
}
