import BeamFFI
import BeamModel
import BeamPlayback
import BeamTesting
import Foundation
import Testing

@testable import BeamPlayer

/// The stats a viewer can ask for, and what a copy of them gives away.
@MainActor
@Suite("Player stats")
struct PlayerStatsTests {
    private let engine = FakePlaybackEngine()
    private let playback = FakePlaybackRepository()
    private let time = Time()

    @MainActor
    private final class Time {
        var now: UInt64 = 0
    }

    private func playing(
        container: String = "mkv",
        sources: [MediaSourceView]? = nil
    ) async -> PlayerModel {
        playback.setSources(
            sources ?? [Fixtures.source(fileId: "file-1", container: container)],
            for: "movie-1"
        )
        let model = PlayerModel(
            request: PlaybackRequest(
                fileId: "file-1",
                mediaId: "movie-1",
                title: "The Third Man",
                startPositionSeconds: 100
            ),
            services: PlayerServices(
                playback: playback,
                catalog: FakeCatalogRepository(),
                telemetry: FakeTelemetryRepository(),
                network: FakeNetwork(),
                makeEngine: { [engine] _ in engine },
                now: { [time] in time.now }
            )
        )
        await model.start()
        engine.simulate {
            $0.hasRenderedFirstFrame = true
            $0.bufferedAhead = 28.4
        }
        return model
    }

    private func values(_ model: PlayerModel) -> [String: String] {
        var values: [String: String] = [:]
        for row in model.statRows() { values[row.label] = row.value }
        return values
    }

    @Test("what the engine measures is told before what the catalogue says")
    func measuredFirst() async {
        engine.measured.videoCodec = "V_MPEG4/ISO/AVC"
        engine.measured.width = 1920
        engine.measured.height = 804
        engine.measured.droppedFrames = 3
        engine.measured.totalFrames = 2400
        engine.measured.connectionBitsPerSecond = 45_200_000

        let stats = values(await playing())

        #expect(stats["Delivery"] == "Original streams, read by Beam")
        #expect(stats["Container"] == "mkv")
        #expect(stats["Video"] == "V_MPEG4/ISO/AVC · 1920x804")
        #expect(stats["Audio"] == "aac · 6 ch")
        // The size over the length, not the 8 Mbps its video track declares.
        #expect(stats["Average bit rate"] == "5.1 Mbps")
        #expect(stats["Dropped frames"] == "3 of 2400")
        #expect(stats["Buffer"] == "28.4 s")
        #expect(stats["Connection"] == "45.2 Mbps")
        #expect(stats["Stalls"] == "0")
        #expect(stats["Position"] == "1:40")
    }

    @Test("what the system player does not say is left out, and the catalogue fills in the rest")
    func systemPlayer() async {
        let stats = values(await playing(container: "mp4"))

        #expect(stats["Delivery"] == "Original file, opened by the system player")
        #expect(stats["Video"] == "h264 · 1920x1080")
        #expect(stats["Dropped frames"] == nil)
        #expect(stats["Connection"] == nil)
    }

    @Test("stalls add up")
    func stallsAddUp() async {
        let model = await playing()
        for length in [1500, 1900] as [UInt64] {
            engine.simulate { $0.status = .buffering(.stall) }
            time.now += length
            engine.simulate { $0.status = .playing }
        }

        #expect(values(model)["Stalls"] == "2 (3.4 s)")
    }

    @Test("a renewed grant opens the same file, whose stalls still count")
    func stallsOutliveAGrant() async {
        playback.setGrantsMedia(true)
        let model = await playing(container: "mp4")
        engine.simulate { $0.status = .buffering(.stall) }
        time.now += 1500
        engine.simulate { $0.status = .playing }

        #expect(await model.renewGrant())

        #expect(engine.loaded.count == 2)
        #expect(values(model)["Stalls"] == "1 (1.5 s)")
    }

    @Test("a later part has its own stalls and bit rate, and not the first one's picture")
    func laterPart() async {
        let files = [("part-1", 9_000_000_000), ("part-2", 3_000_000_000)] as [(String, UInt64)]
        var source = Fixtures.source(fileId: "part-1")
        source.parts = files.map { fileId, sizeBytes in
            SourcePartView(
                fileId: fileId,
                partNumber: nil,
                sizeBytes: sizeBytes,
                durationSecs: 3000,
                streamUrl: "https://beam.invalid/v1/files/\(fileId)/stream",
                subtitleTracks: [],
                chapters: [],
                markers: [],
                trickplay: nil
            )
        }
        playback.setPlan(
            Fixtures.plan(parts: files.map { Fixtures.part(fileId: $0.0) }),
            for: "file-1"
        )
        let model = await playing(sources: [source])
        engine.simulate { $0.status = .buffering(.stall) }
        time.now += 1500
        engine.simulate { $0.status = .playing }
        #expect(values(model)["Video"] == "h264 · 1920x1080")
        #expect(values(model)["Average bit rate"] == "24.0 Mbps")
        #expect(values(model)["Stalls"] == "1 (1.5 s)")

        model.seek(to: 4000)
        await model.pendingWork?.value

        #expect(values(model)["Video"] == nil)
        #expect(values(model)["Average bit rate"] == "8.0 Mbps")
        #expect(values(model)["Stalls"] == "0")
    }

    @Test("nothing is said of this device's buffer while a receiver plays")
    func onAReceiver() async {
        let model = await playing(container: "mp4")
        engine.simulate { $0.isExternal = true }

        #expect(values(model)["Delivery"] == "Original file, on another device")
        #expect(values(model)["Buffer"] == nil)
    }

    @Test("a copy names neither the title, the file nor the server")
    func copyIsRedacted() async {
        let report = StatRow.report(await playing().statRows())

        #expect(report.contains("Video: h264 · 1920x1080"))
        for secret in ["The Third Man", "file-1", "movie-1", "beam.invalid", "beam_session"] {
            #expect(!report.contains(secret))
        }
    }
}
