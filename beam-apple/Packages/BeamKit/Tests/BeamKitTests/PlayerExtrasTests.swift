import BeamCore
import BeamFFI
import BeamModel
import BeamPlayback
import BeamTesting
import CoreGraphics
import Foundation
import ImageIO
import Testing
import UniformTypeIdentifiers

@testable import BeamPlayer

/// Skips, chapters, scrub previews, and handing a file to a television or
/// another app.
///
/// Which span is on offer where, which tile pictures a moment and which version
/// a receiver plays are the core's to decide and are tested there. This is what
/// becomes of its answers.
@MainActor
@Suite("Player extras")
struct PlayerExtrasTests {
    private let engine = FakePlaybackEngine()
    private let playback = FakePlaybackRepository()
    private let catalog = FakeCatalogRepository()
    private let fetched = Fetched()

    /// Every sheet asked of the server, in order.
    @MainActor
    private final class Fetched {
        var sheets: [String] = []

        func record(_ address: URL) { sheets.append(address.lastPathComponent) }
    }

    private static let episode = PlaybackRequest(
        fileId: "file-1",
        mediaId: "show-1",
        episodeId: "episode-1",
        title: "Pole to Pole"
    )

    /// An episode of `parts`, playing.
    private func playing(
        _ parts: [PlaybackPart],
        skips: SkipPreferences = SkipPreferences(),
        sources: [MediaSourceView] = [Fixtures.source(container: "mp4")],
        sheet: Data = Data()
    ) async -> PlayerModel {
        engine.duration = 3000
        playback.setGrantsMedia(true)
        playback.setSources(sources, for: "episode-1")
        for part in parts { playback.setPlan(Fixtures.plan(parts: parts), for: part.fileId) }
        let model = PlayerModel(
            request: Self.episode,
            services: PlayerServices(
                playback: playback,
                catalog: catalog,
                telemetry: FakeTelemetryRepository(),
                network: FakeNetwork(),
                makeEngine: { [engine] _ in engine },
                loadSheet: { [fetched] address, _ in
                    await fetched.record(address)
                    return sheet
                }
            ),
            skips: skips
        )
        await model.start()
        return model
    }

    private static func part(
        _ fileId: String = "file-1",
        markers: [PlaybackMarker] = [],
        chapters: [Chapter] = [],
        trickplay: Trickplay? = nil
    ) -> PlaybackPart {
        var part = Fixtures.part(fileId: fileId)
        part.markers = markers
        part.chapters = chapters
        part.trickplay = trickplay
        return part
    }

    private static let intro = PlaybackMarker(kind: .intro, startMs: 20_000, endMs: 60_000)
    private static let credits = PlaybackMarker(
        kind: .credits,
        startMs: 2_800_000,
        endMs: 2_998_000
    )

    // MARK: - Skips

    @Test("skipping lands at the end of the span, and reports it")
    func skipLandsAtTheEnd() async {
        let model = await playing([Self.part(markers: [Self.intro])])
        #expect(model.skipOffer == nil)

        engine.simulate { $0.position = 30 }
        #expect(model.skipOffer?.kind == .intro)
        #expect(await model.skipAhead() == nil)

        #expect(engine.seeks == [60])
        #expect(model.skipOffer == nil)
        await eventually { playback.reports().contains { $0.position == 60 && $0.forced } }
    }

    @Test("a kind that skips itself does so when playback gets there, not when the viewer does")
    func automaticSkip() async {
        let model = await playing(
            [Self.part(markers: [Self.intro])],
            skips: SkipPreferences(intro: .automatic)
        )

        engine.simulate { $0.position = 4 }
        engine.simulate { $0.position = 8.5 }
        engine.simulate { $0.position = 13 }
        engine.simulate { $0.position = 17.5 }
        engine.simulate { $0.position = 20.5 }
        await model.pendingWork?.value
        #expect(engine.seeks == [60])

        // Back into the middle of it, on purpose.
        model.seek(to: 30)
        await model.pendingWork?.value
        engine.simulate { $0.position = 30.5 }
        #expect(engine.seeks == [60, 30])
        #expect(model.skipOffer?.kind == .intro)
    }

    @Test("a kind set to nothing is played like the rest")
    func skipTurnedOff() async {
        let model = await playing(
            [Self.part(markers: [Self.intro])],
            skips: SkipPreferences(intro: .nothing)
        )

        engine.simulate { $0.position = 30 }

        #expect(model.skipOffer == nil)
    }

    @Test("credits with nothing after them lead to the next episode, with this one at its end")
    func creditsLeadToTheNextEpisode() async {
        catalog.setUpNext(Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"))
        let model = await playing([Self.part(markers: [Self.credits])])
        engine.simulate { $0.position = 2_900 }
        #expect(model.skipPlaysNext)

        let next = await model.skipAhead()

        #expect(next?.id == "episode-2")
        await eventually { playback.reports().contains { $0.position == 3000 && $0.forced } }
    }

    @Test("credits of a part with another after it lead into that part")
    func creditsLeadToTheNextPart() async {
        catalog.setUpNext(Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"))
        let model = await playing([Self.part(markers: [Self.credits]), Self.part("file-1b")])
        engine.simulate { $0.position = 2_900 }
        #expect(!model.skipPlaysNext)

        let next = await model.skipAhead()

        #expect(next == nil)
        #expect(model.partLabel == "Part 2 of 2")
        #expect(model.snapshot.position == 3000)
    }

    // MARK: - Chapters

    @Test("chapters of every part make one list, on the film's own timeline")
    func chaptersSpanParts() async {
        let model = await playing([
            Self.part(chapters: [
                Chapter(startMs: 0, endMs: 1_000_000, title: "Arrival"),
                Chapter(startMs: 1_000_000, endMs: 3_000_000, title: nil),
            ]),
            Self.part("file-1b", chapters: [Chapter(startMs: 0, endMs: 9_000, title: "Return")]),
        ])

        #expect(model.chapters.map(\.title) == ["Arrival", "Chapter 2", "Return"])
        #expect(model.chapters.map(\.start) == [0, 1000, 3000])
        #expect(model.chapter(at: 2_999)?.title == "Chapter 2")
    }

    // MARK: - Scrub previews

    /// Four pictures on two sheets, a picture every `interval` seconds.
    private static func trickplay(_ name: String, every interval: UInt32 = 750) -> Trickplay {
        Trickplay(
            intervalMs: interval * 1000,
            tileWidth: 32,
            tileHeight: 18,
            columns: 2,
            rows: 1,
            tileCount: 4,
            sheetUrls: ["\(name)-0", "\(name)-1"].map { "https://beam.invalid/sheets/\($0)" }
        )
    }

    /// A sheet of two pictures side by side.
    private static func sheet() throws -> Data {
        let context = try #require(
            CGContext(
                data: nil,
                width: 64,
                height: 18,
                bitsPerComponent: 8,
                bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            )
        )
        let data = NSMutableData()
        let destination = try #require(
            CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)
        )
        CGImageDestinationAddImage(destination, try #require(context.makeImage()), nil)
        #expect(CGImageDestinationFinalize(destination))
        return Data(referencing: data)
    }

    @Test("sheets are fetched once scrubbing starts, each once, from the part being looked at")
    func sheetsAreFetchedAsNeeded() async throws {
        let model = await playing(
            [
                Self.part(trickplay: Self.trickplay("first")),
                Self.part("file-1b", trickplay: Self.trickplay("second")),
            ],
            sheet: try Self.sheet()
        )
        engine.simulate { $0.position = 100 }
        #expect(fetched.sheets.isEmpty, "a sheet was fetched with nobody scrubbing")

        for moment in [10.0, 800, 10, 1600, 3010, 10] {
            model.preview(at: moment)
            await model.previews.pendingFetch?.value
            #expect(model.previews.picture?.width == 32)
        }
        #expect(fetched.sheets == ["first-0", "first-1", "second-0"])

        model.preview(at: nil)
        #expect(model.previews.picture == nil)
    }

    @Test("a film with no sheets shows no picture and asks for none")
    func noSheets() async {
        let model = await playing([Self.part()])

        model.preview(at: 10)

        #expect(model.previews.picture == nil)
        #expect(fetched.sheets.isEmpty)
    }

    // MARK: - Televisions and other apps

    @Test("what a television can be handed holds a grant to the one file, and no session")
    func receiversGetAGrant() async throws {
        _ = await playing([Self.part()])

        let item = try #require(engine.loaded.first)
        #expect(item.headers.isEmpty)
        #expect(item.url.query() == "grant=grant-1")
        #expect(playback.granted() == ["file-1"])
    }

    @Test("without a grant it still plays here, with the session")
    func playsWithoutAGrant() async throws {
        playback.setSources([Fixtures.source(container: "mp4")], for: "episode-1")
        let model = PlayerModel(
            request: Self.episode,
            services: PlayerServices(
                playback: playback,
                catalog: catalog,
                telemetry: FakeTelemetryRepository(),
                network: FakeNetwork(),
                makeEngine: { [engine] _ in engine }
            )
        )
        await model.start()

        #expect(engine.loaded.first?.headers == ["Cookie": "beam_session=opaque"])
        #expect(model.snapshot.status == .playing)
    }

    @Test("a grant that is running out is replaced where the film is, and it plays on")
    func grantIsRenewed() async {
        let model = await playing([Self.part()])
        engine.simulate { $0.position = 900 }

        #expect(await model.renewGrant())

        #expect(engine.loaded.last?.url.query() == "grant=grant-2")
        #expect(engine.loaded.last?.startPositionSeconds == 900)
        #expect(model.snapshot.status == .playing)

        playback.setGrantsMedia(false)
        #expect(await model.renewGrant() == false, "a refusal is something to try again")
        #expect(engine.loaded.count == 2, "and what is playing is left alone")
        #expect(model.snapshot.status == .playing)
    }

    @Test("a television that cannot play this version is given one it can, at the same place")
    func televisionGetsAVersionItPlays() async {
        let model = await playing(
            [Self.part()],
            sources: [
                Fixtures.source(container: "mp4", videoCodec: "av1"),
                Fixtures.source(fileId: "file-2", container: "mp4"),
            ]
        )
        engine.simulate { $0.position = 900 }

        engine.simulate { $0.isExternal = true }
        await model.pendingWork?.value

        #expect(playback.granted() == ["file-1", "file-2"])
        #expect(engine.loaded.last?.startPositionSeconds == 900)
        #expect(model.notice?.undoFileId == "file-1")
    }

    @Test("another player is given a grant, and this one pauses")
    func openElsewhere() async throws {
        let model = await playing([Self.part()])

        model.openElsewhere()
        await model.pendingWork?.value

        let url = try #require(model.elsewhere?.url)
        #expect(url.path() == "/v1/files/file-1/stream")
        #expect(url.query() == "grant=grant-2")
        #expect(!url.absoluteString.contains("beam_session"))
        #expect(!model.isPlaying)
    }

    @Test("with no link to be had, the reason is said and the film plays on")
    func openElsewhereRefused() async {
        let model = await playing([Self.part()])
        playback.setGrantsMedia(false)

        model.openElsewhere()
        await model.pendingWork?.value

        #expect(model.elsewhere == nil)
        #expect(model.notice != nil)
        #expect(model.isPlaying)
    }

    // MARK: - Settings

    @Test("choices stored before skips existed are kept, and skips start as buttons")
    func olderPreferencesAreKept() throws {
        let stored = """
            {"theme":"dark","quality":"smallest","autoplayNextEpisode":false,\
            "allowSoftwareDecode":true,"allowCellularDownloads":true}
            """

        let read = try JSONDecoder().decode(UserPreferences.self, from: Data(stored.utf8))

        #expect(
            read
                == UserPreferences(
                    theme: .dark,
                    quality: .smallest,
                    autoplayNextEpisode: false,
                    allowSoftwareDecode: true,
                    allowCellularDownloads: true
                )
        )
        var chosen = read
        chosen.skips.credits = .automatic
        let again = try JSONDecoder().decode(
            UserPreferences.self,
            from: JSONEncoder().encode(chosen)
        )
        #expect(again == chosen)
    }
}
