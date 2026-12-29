import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// One title: its metadata, its episodes, and every file behind it.
///
/// Sources are loaded beside the detail rather than on demand, because the
/// detail screen is where a viewer decides *whether* something will play. Under
/// direct play (ADR-0004) that is not a detail hidden behind a menu -- a title
/// whose only file this device cannot decode should say so before the play
/// button is pressed, not after.
@MainActor
@Observable
public final class DetailModel {
    /// The title.
    public private(set) var detail: LoadState<MediaDetail> = .idle
    /// Every file behind it, playable or not.
    public private(set) var sources: [MediaSourceView] = []
    /// The core's pick, and why the rest were rejected.
    public private(set) var selection: SourceSelection?
    /// The file the viewer has chosen, overriding the core's pick.
    public private(set) var chosenFileId: String?
    /// The core's reason nothing plays, when its selection failed.
    ///
    /// A failed selection carries no `SourceSelection`, so the rejections are
    /// not on `selection`: the core puts its first one in the `NotFound` it
    /// fails with, and this keeps it.
    private var selectionRejection: String?
    /// Whether the connection is being timed, for the versions to be judged by.
    public private(set) var isMeasuringLink = false
    /// Whether the connection was metered when the page last looked.
    private var isMetered = false
    /// Set when marking something failed, for a transient banner.
    public var actionMessage: String?

    /// Which season is showing, for a show.
    public var selectedSeason: UInt32 = 1

    @ObservationIgnored private let mediaId: String
    @ObservationIgnored private let catalog: any CatalogRepository
    @ObservationIgnored private let playback: any PlaybackRepository
    @ObservationIgnored private let quality: QualityPreference
    @ObservationIgnored private let network: any NetworkAvailability
    /// Counts the times the title was read, so a speed that arrives after a
    /// later one can be told apart.
    @ObservationIgnored private var reads = 0

    /// Build a model for one title.
    public init(
        mediaId: String,
        catalog: any CatalogRepository,
        playback: any PlaybackRepository,
        quality: QualityPreference,
        network: any NetworkAvailability
    ) {
        self.mediaId = mediaId
        self.catalog = catalog
        self.playback = playback
        self.quality = quality
        self.network = network
    }

    /// The file that would play if the viewer pressed play now.
    ///
    /// The viewer's explicit choice wins over the core's, and only falls back
    /// to the core's pick when they have not made one.
    public var effectiveFileId: String? {
        chosenFileId ?? selection?.source.fileId
    }

    /// Whether anything here can play on this device.
    public var hasPlayableSource: Bool {
        selection != nil
    }

    /// Why nothing plays, when nothing does.
    ///
    /// Built from the core's rejection reasons rather than invented, so the
    /// explanation matches the decision that was actually made.
    public var unplayableReason: String? {
        guard selection == nil, !sources.isEmpty else { return nil }
        if let rejection = selectionRejection, !rejection.isEmpty {
            return rejection
        }
        return "No file behind this title can be played on this device."
    }

    /// Load the title and its sources.
    public func load() async {
        detail = .loading
        await read()
        if let first = seasons.first { selectedSeason = first.seasonNumber }
        await fitToLink()
    }

    /// Read the title again, leaving what is on screen there until it arrives.
    ///
    /// For after something changed how much of it is watched: the page keeps
    /// its place, its season and the file chosen.
    public func refresh() async {
        guard detail.value != nil else { return await load() }
        await read()
        await fitToLink()
    }

    private func read() async {
        reads += 1
        async let detailResult = loadDetail()
        async let sourcesResult = loadSources()
        let (loadedDetail, loadedSources) = await (detailResult, sourcesResult)

        // A page that is out of date is better than the reason it could not be
        // read again.
        guard loadedDetail.value != nil || detail.value == nil else { return }
        detail = loadedDetail
        sources = loadedSources.sources
        selection = loadedSources.selection
        selectionRejection = loadedSources.rejection
    }

    /// How many of the files play here.
    private var playableCount: Int {
        guard let selection else { return 0 }
        return 1 + selection.rejected.filter { RejectedSource.isChoosable($0) }.count
    }

    /// Whether to offer the viewer a measurement: on a metered connection the
    /// bytes it takes are theirs to spend.
    public var canMeasureLink: Bool {
        isMetered && playableCount > 1 && selection?.linkBps == nil
    }

    /// Measure the connection, as the viewer asked, and choose again.
    public func measureLink() async {
        await fitToLink(isAllowedByViewer: true)
    }

    /// Choose again for the speed of the link, once it is known. The page is on
    /// screen meanwhile, with what was chosen without it.
    private func fitToLink(isAllowedByViewer: Bool = false) async {
        guard playableCount > 1, let network = await network.current() else { return }
        isMetered = network.isMetered
        let current = reads
        isMeasuringLink = true
        let speed = await playback.linkSpeed(
            network: network.id,
            mayMeasure: isAllowedByViewer || !network.isMetered
        )
        isMeasuringLink = false
        guard current == reads, speed != selection?.linkBps,
            let fitting = try? await playback.selectSource(
                mediaId: mediaId,
                policy: quality.policy,
                linkBps: speed
            ),
            current == reads
        else {
            return
        }
        selection = fitting
    }

    /// Mark a title, a season or an episode watched or unwatched.
    ///
    /// The page is read again rather than edited: marking an episode changes
    /// its season's count and its show's, and the server does the counting.
    public func setWatched(_ watched: Bool, id: String) async {
        do {
            try await playback.setWatched(watched, id: id)
        } catch {
            actionMessage =
                watched
                ? "It could not be marked watched." : "It could not be marked unwatched."
            return
        }
        await refresh()
    }

    /// Choose a specific file, overriding the core's pick.
    ///
    /// Only a source this device can play can be chosen: offering the choice
    /// and then failing to play it would be worse than not offering it, and
    /// the reason is already on screen beside it. A source the core set aside
    /// only as not the best match, or as more than the link carries, does play,
    /// so it can be chosen.
    public func choose(fileId: String) {
        let rejection = selection?.rejected.first { $0.fileId == fileId }
        guard sources.contains(where: { $0.fileId == fileId }),
            RejectedSource.isChoosable(rejection)
        else {
            return
        }
        chosenFileId = fileId
    }

    /// Whether pressing play carries on from where the viewer stopped.
    public var canResume: Bool {
        (summary?.startPositionSecs ?? 0) > 0
    }

    /// Whether the viewer chose the file that would play.
    public var isSourcePicked: Bool { chosenFileId != nil }

    /// Build a playback request for the current choice.
    ///
    /// It starts where the core says: at the viewer's place, unless that is so
    /// near the end that the title counts as finished.
    public func playbackRequest(fromBeginning: Bool = false) -> PlaybackRequest? {
        guard let fileId = effectiveFileId, let summary else { return nil }
        return PlaybackRequest(
            fileId: fileId,
            mediaId: mediaId,
            episodeId: nil,
            title: summary.title,
            subtitle: summary.year.map(String.init),
            artworkUrl: summary.backdropUrl ?? summary.posterUrl,
            startPositionSeconds: fromBeginning ? 0 : summary.startPositionSecs
        )
    }

    /// A playback request for one episode.
    public func playbackRequest(for episode: EpisodeSummary) -> PlaybackRequest? {
        guard let fileId = episode.fileId, let summary else { return nil }
        return PlaybackRequest(
            fileId: fileId,
            mediaId: mediaId,
            episodeId: episode.id,
            title: summary.title,
            subtitle: "Episode \(episode.episodeNumber) - \(episode.title)",
            artworkUrl: episode.thumbnailUrl ?? summary.posterUrl,
            startPositionSeconds: episode.startPositionSecs
        )
    }

    /// The title's own summary, whichever kind it is.
    public var summary: MediaSummary? {
        switch detail.value {
        case .movie(let summary, _, _, _): summary
        case .show(let summary, _, _, _): summary
        case nil: nil
        }
    }

    /// The people in its cast, top-billed first; empty while none is known.
    public var cast: [CreditedPerson] {
        switch detail.value {
        case .movie(_, let cast, _, _): cast
        case .show(_, _, let cast, _): cast
        case nil: []
        }
    }

    /// The people in its crew.
    public var crew: [CreditedPerson] {
        switch detail.value {
        case .movie(_, _, let crew, _): crew
        case .show(_, _, _, let crew): crew
        case nil: []
        }
    }

    /// The collection a film is in; `nil` for one in none, and for a show.
    public var collection: CollectionRef? {
        if case .movie(_, _, _, let collection) = detail.value { return collection }
        return nil
    }

    /// The seasons, for a show.
    public var seasons: [SeasonSummary] {
        if case .show(_, let seasons, _, _) = detail.value { return seasons }
        return []
    }

    /// The selected season.
    public var season: SeasonSummary? {
        seasons.first { $0.seasonNumber == selectedSeason }
    }

    /// The episodes in the selected season.
    public var episodesInSelectedSeason: [EpisodeSummary] {
        season?.episodes ?? []
    }

    private func loadDetail() async -> LoadState<MediaDetail> {
        do {
            return .loaded(try await catalog.detail(mediaId: mediaId))
        } catch {
            return .failed(BeamFailure.from(error).message)
        }
    }

    private func loadSources() async -> (
        sources: [MediaSourceView], selection: SourceSelection?, rejection: String?
    ) {
        let loaded = (try? await playback.sources(mediaId: mediaId)) ?? []
        // A failed selection is not an error to show: it means nothing here
        // plays on this device, which `unplayableReason` explains from the
        // core's first rejection, the detail of the failure it raised.
        do {
            let picked = try await playback.selectSource(
                mediaId: mediaId,
                policy: quality.policy,
                // As of the last time, so that a page read again does not go
                // back on its choice until the link has answered.
                linkBps: selection?.linkBps
            )
            return (loaded, picked, nil)
        } catch {
            return (loaded, nil, BeamFailure.from(error).detail)
        }
    }
}
