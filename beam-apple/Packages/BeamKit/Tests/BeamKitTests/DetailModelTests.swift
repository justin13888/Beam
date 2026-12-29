import BeamCore
import BeamFFI
import BeamModel
import BeamTesting
import Foundation
import Testing

@testable import BeamDetail

/// One title's page, and the source choice it presents.
@MainActor
@Suite("Detail model")
struct DetailModelTests {
    private func makeModel(
        catalog: FakeCatalogRepository,
        playback: FakePlaybackRepository,
        network: FakeNetwork = FakeNetwork()
    ) -> DetailModel {
        DetailModel(
            mediaId: "movie-1",
            catalog: catalog,
            playback: playback,
            quality: .best,
            network: network
        )
    }

    @Test("a title loads with its sources and the core's pick")
    func loadsSourcesAndSelection() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let playable = Fixtures.source(fileId: "file-1")
        playback.setSources([playable, Fixtures.source(fileId: "file-2")], for: "movie-1")
        playback.setSelection(Fixtures.selection(source: playable))

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()

        #expect(model.sources.count == 2)
        #expect(model.effectiveFileId == "file-1")
        #expect(model.hasPlayableSource)
    }

    @Test("a rejected source cannot be chosen")
    func rejectedSourceIsNotSelectable() async {
        // Offering the choice and then failing to play it would be worse than
        // not offering it -- and the reason is already on screen beside it.
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let playable = Fixtures.source(fileId: "file-1")
        let unplayable = Fixtures.source(fileId: "file-2", videoCodec: "vc1")
        playback.setSources([playable, unplayable], for: "movie-1")
        playback.setSelection(
            Fixtures.selection(
                source: playable,
                rejected: [Fixtures.rejection(fileId: "file-2")]
            )
        )

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        model.choose(fileId: "file-2")

        #expect(model.effectiveFileId == "file-1", "a rejected source was chosen")
    }

    @Test("a version the policy did not pick can still be chosen")
    func notBestMatchIsSelectable() async {
        // The core reports every playable file it did not choose as a
        // rejection, so "has a rejection" is not "cannot play" (#549).
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let best = Fixtures.source(fileId: "file-1")
        let other = Fixtures.source(fileId: "file-2")
        let gone = Fixtures.source(fileId: "file-3")
        playback.setSources([best, other, gone], for: "movie-1")
        playback.setSelection(
            Fixtures.selection(
                source: best,
                rejected: [
                    RejectedSource(
                        fileId: "file-2",
                        reason: .excludedByPolicy,
                        cause: .notBestMatch,
                        detail: ""
                    ),
                    RejectedSource(
                        fileId: "file-3",
                        reason: .excludedByPolicy,
                        cause: .noLongerAvailable,
                        detail: ""
                    ),
                ]
            )
        )

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        model.choose(fileId: "file-3")
        #expect(model.effectiveFileId == "file-1", "a file that is gone was chosen")

        model.choose(fileId: "file-2")
        #expect(model.effectiveFileId == "file-2")
    }

    @Test("a playable source the viewer picks wins over the core's pick")
    func explicitChoiceWins() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let first = Fixtures.source(fileId: "file-1")
        let second = Fixtures.source(fileId: "file-2")
        playback.setSources([first, second], for: "movie-1")
        playback.setSelection(Fixtures.selection(source: first))

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        model.choose(fileId: "file-2")

        #expect(model.effectiveFileId == "file-2")
    }

    @Test("nothing playable is explained rather than left as a dead button")
    func unplayableTitleExplainsItself() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        playback.setSources([Fixtures.source(fileId: "file-1", videoCodec: "vc1")], for: "movie-1")
        playback.setSelection(nil)

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()

        #expect(!model.hasPlayableSource)
        #expect(model.unplayableReason != nil)
        #expect(model.playbackRequest() == nil)
    }

    @Test("nothing playable is explained by the core's rejection, not a generic line")
    func unplayableReasonNamesTheRejection() async {
        // A failed selection has no `SourceSelection` to read rejections off:
        // the core's first one arrives as the detail of the `NotFound` it
        // fails with, and the viewer should see that (#550).
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        playback.setSources([Fixtures.source(fileId: "file-1", videoCodec: "vc1")], for: "movie-1")
        let rejection = "This device cannot decode VC-1 video."
        playback.failSelection(rejection: rejection)

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()

        #expect(!model.hasPlayableSource)
        #expect(model.unplayableReason == rejection)
    }

    @Test("an empty core rejection falls back to the generic line, not a blank reason")
    func emptyRejectionFallsBackToGenericReason() async {
        // The core emits an empty detail for a not-best-match rejection; a
        // blank string would leave the viewer with no explanation at all.
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        playback.setSources([Fixtures.source(fileId: "file-1", videoCodec: "vc1")], for: "movie-1")
        playback.failSelection(rejection: "")

        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()

        #expect(!model.hasPlayableSource)
        #expect(
            model.unplayableReason == "No file behind this title can be played on this device."
        )
    }

    // MARK: - The connection

    /// A film whose best version needs more than the 24 Mbit/s there are.
    private func film() -> (FakeCatalogRepository, FakePlaybackRepository) {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let large = Fixtures.source(fileId: "file-1", requiredBps: 75_000_000)
        let small = Fixtures.source(fileId: "file-2", requiredBps: 10_000_000)
        playback.setSources([large, small], for: "movie-1")
        playback.setSelection(
            Fixtures.selection(
                source: large,
                rejected: [Self.setAside("file-2", for: .notBestMatch)]
            )
        )
        playback.setLinkSelection(
            Fixtures.selection(
                source: small,
                rejected: [Self.setAside("file-1", for: .exceedsLink(requiredBps: 75_000_000))],
                reason: .fitsLink
            )
        )
        playback.setLinkSpeed(measurable: 24_000_000)
        return (catalog, playback)
    }

    private static func setAside(_ fileId: String, for cause: RejectionCause) -> RejectedSource {
        RejectedSource(fileId: fileId, reason: .excludedByPolicy, cause: cause, detail: "")
    }

    @Test("the page is there before the link is measured, and then plays what fits it")
    func linkIsMeasuredBehindThePage() async {
        let (catalog, playback) = film()
        let model = makeModel(catalog: catalog, playback: playback)
        var shown: String?
        playback.setWhileTimingLink { shown = model.effectiveFileId }

        await model.load()

        #expect(shown == "file-1")
        #expect(model.effectiveFileId == "file-2")
        #expect(model.selection?.linkBps == 24_000_000)
        #expect(playback.speedsAsked().map(\.mayMeasure) == [true])
        #expect(!model.canMeasureLink)

        model.choose(fileId: "file-1")
        #expect(model.effectiveFileId == "file-1", "what the link cannot carry still plays")
    }

    @Test("a version picked while the link is measured stays picked")
    func pickOutlivesTheMeasurement() async {
        let (catalog, playback) = film()
        let model = makeModel(catalog: catalog, playback: playback)
        playback.setWhileTimingLink { model.choose(fileId: "file-1") }

        await model.load()

        #expect(model.selection?.source.fileId == "file-2")
        #expect(model.playbackRequest()?.fileId == "file-1")
        #expect(model.isSourcePicked)
    }

    @Test("a metered link is measured only when the viewer says so")
    func meteredLinkIsMeasuredOnRequest() async {
        let (catalog, playback) = film()
        let model = makeModel(
            catalog: catalog,
            playback: playback,
            network: FakeNetwork(NetworkState(id: "cellular", isMetered: true))
        )

        await model.load()
        #expect(playback.speedsAsked().map(\.mayMeasure) == [false])
        #expect(model.effectiveFileId == "file-1")
        #expect(model.canMeasureLink)

        await model.measureLink()
        #expect(playback.speedsAsked().map(\.mayMeasure) == [false, true])
        #expect(model.effectiveFileId == "file-2")
        #expect(!model.canMeasureLink)
    }

    @Test("a title with one version that plays has nothing to measure for")
    func onlyVersionIsNotMeasuredFor() async {
        let (catalog, playback) = film()
        playback.setSelection(
            Fixtures.selection(rejected: [Fixtures.rejection(fileId: "file-2")])
        )

        await makeModel(catalog: catalog, playback: playback).load()

        #expect(playback.speedsAsked().isEmpty)
    }

    @Test("a show opens on its first season")
    func showOpensOnFirstSeason() async {
        let catalog = FakeCatalogRepository()
        let episode = EpisodeSummary(
            id: "episode-1",
            episodeNumber: 1,
            title: "Pole to Pole",
            description: nil,
            thumbnailUrl: nil,
            airDate: nil,
            durationSecs: 3000,
            fileId: "file-9"
        )
        catalog.setDetail(
            .show(
                summary: Fixtures.show(),
                seasons: [
                    SeasonSummary(
                        seasonNumber: 2,
                        posterUrl: nil,
                        episodeRuntimeMinutes: 50,
                        genres: [],
                        episodes: [episode]
                    )
                ]
            ),
            for: "movie-1"
        )
        let model = makeModel(catalog: catalog, playback: FakePlaybackRepository())

        await model.load()

        // The first season a show has, not the literal number one: a show whose
        // first indexed season is 2 should not open on an empty season 1.
        #expect(model.selectedSeason == 2)
        #expect(model.episodesInSelectedSeason.count == 1)
    }

    @Test("an episode with no indexed file yields no playback request")
    func unindexedEpisodeCannotPlay() async {
        let catalog = FakeCatalogRepository()
        let episode = EpisodeSummary(
            id: "episode-1",
            episodeNumber: 1,
            title: "Missing",
            description: nil,
            thumbnailUrl: nil,
            airDate: nil,
            durationSecs: nil,
            fileId: nil
        )
        catalog.setDetail(
            .show(
                summary: Fixtures.show(),
                seasons: [
                    SeasonSummary(
                        seasonNumber: 1,
                        posterUrl: nil,
                        episodeRuntimeMinutes: nil,
                        genres: [],
                        episodes: [episode]
                    )
                ]
            ),
            for: "movie-1"
        )
        let model = makeModel(catalog: catalog, playback: FakePlaybackRepository())
        await model.load()

        #expect(model.playbackRequest(for: episode) == nil)
    }

    // MARK: - Where it starts, and what is watched

    private func model(of summary: MediaSummary) async -> (DetailModel, FakeCatalogRepository) {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: summary), for: "movie-1")
        let playback = FakePlaybackRepository()
        playback.setSelection(Fixtures.selection())
        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        return (model, catalog)
    }

    @Test("a title starts where the core says, or from the beginning when asked")
    func titleStartsAtTheCoresPosition() async {
        let (model, _) = await model(of: Fixtures.movie(startPositionSecs: 1200))

        #expect(model.canResume)
        #expect(model.playbackRequest()?.startPositionSeconds == 1200)
        #expect(model.playbackRequest(fromBeginning: true)?.startPositionSeconds == 0)
    }

    @Test("an episode starts where the core says")
    func episodeStartsAtTheCoresPosition() async {
        let episode = Fixtures.episode(startPositionSecs: 640)
        let catalog = FakeCatalogRepository()
        catalog.setDetail(
            .show(summary: Fixtures.show(), seasons: [Fixtures.season(episodes: [episode])]),
            for: "movie-1"
        )
        let model = makeModel(catalog: catalog, playback: FakePlaybackRepository())
        await model.load()

        #expect(model.playbackRequest(for: episode)?.startPositionSeconds == 640)
    }

    @Test("an entry left near its end starts again, whichever row it is played from")
    func nearlyFinishedEntriesStartAgain() {
        let nearEnd = Fixtures.continueWatching(positionSecs: 6200, durationSecs: 6240)
        let midway = Fixtures.continueWatching(positionSecs: 1200, durationSecs: 6240)

        #expect(nearEnd.playbackRequest.startPositionSeconds == 0)
        #expect(midway.playbackRequest.startPositionSeconds == 1200)
    }

    @Test("reading a page again shows the viewer's new place and keeps the file chosen")
    func refreshKeepsThePage() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie()), for: "movie-1")
        let playback = FakePlaybackRepository()
        let sources = ["file-1", "file-2"].map { Fixtures.source(fileId: $0) }
        playback.setSources(sources, for: "movie-1")
        playback.setSelection(Fixtures.selection(source: sources[0]))
        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        model.choose(fileId: "file-2")
        #expect(!model.canResume)

        catalog.setDetail(.movie(summary: Fixtures.movie(startPositionSecs: 900)), for: "movie-1")
        await model.refresh()

        #expect(model.playbackRequest()?.startPositionSeconds == 900)
        #expect(model.playbackRequest()?.fileId == "file-2")
        #expect(model.isSourcePicked)
    }

    @Test("marking an episode watched tells the server and shows what it says")
    func markingAnEpisodeWatched() async {
        func show(episodePlayed: Bool) -> MediaDetail {
            .show(
                summary: Fixtures.show(),
                seasons: [
                    Fixtures.season(id: "season-1", number: 1, episodes: []),
                    Fixtures.season(
                        id: "season-2",
                        number: 2,
                        episodes: [Fixtures.episode(played: episodePlayed)]
                    ),
                ]
            )
        }
        let catalog = FakeCatalogRepository()
        catalog.setDetail(show(episodePlayed: false), for: "movie-1")
        let playback = FakePlaybackRepository()
        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()
        model.selectedSeason = 2

        catalog.setDetail(show(episodePlayed: true), for: "movie-1")
        await model.setWatched(true, id: "episode-1")

        #expect(playback.markedWatched().map(\.id) == ["episode-1"])
        #expect(playback.markedWatched().map(\.watched) == [true])
        #expect(model.selectedSeason == 2, "marking an episode left its season")
        #expect(model.episodesInSelectedSeason.first?.played == true)
    }

    @Test("a mark the server refused is said, and changes nothing")
    func refusedMarkIsReported() async {
        let catalog = FakeCatalogRepository()
        catalog.setDetail(.movie(summary: Fixtures.movie(played: true)), for: "movie-1")
        let playback = FakePlaybackRepository()
        let model = makeModel(catalog: catalog, playback: playback)
        await model.load()

        playback.fail(with: BeamFailure(message: "no"))
        await model.setWatched(false, id: "movie-1")

        #expect(model.actionMessage?.contains("unwatched") == true)
        #expect(model.summary?.played == true)
    }
}
