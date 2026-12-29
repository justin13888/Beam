import BeamCore
import BeamFFI
import BeamModel
import Foundation

/// Builders for the core's records.
///
/// Builders rather than struct literals scattered through the tests, for the
/// reason `beam-domain`'s test-utils exist: a generated record gains a field
/// and every literal in the suite stops compiling, where a builder gains one
/// default. Mirrors `core/testing/Fixtures.kt`.
public enum Fixtures {
    /// A movie in the catalogue.
    public static func movie(
        id: String = "movie-1",
        title: String = "The Third Man",
        year: UInt32? = 1949,
        posterUrl: String? = "https://example.invalid/poster.jpg",
        played: Bool = false,
        startPositionSecs: Double = 0
    ) -> MediaSummary {
        MediaSummary(
            id: id,
            kind: .movie,
            title: title,
            originalTitle: title,
            year: year,
            description: "A writer arrives in postwar Vienna.",
            posterUrl: posterUrl,
            backdropUrl: "https://example.invalid/backdrop.jpg",
            genres: ["Film-Noir", "Mystery"],
            runtimeMinutes: 104,
            tmdbRating: 82,
            fileId: "file-\(id)",
            seasonCount: 0,
            episodeCount: 0,
            played: played,
            startPositionSecs: startPositionSecs
        )
    }

    /// A show in the catalogue.
    public static func show(
        id: String = "show-1",
        title: String = "Pole to Pole",
        seasonCount: UInt32 = 2,
        episodeCount: UInt32 = 16
    ) -> MediaSummary {
        MediaSummary(
            id: id,
            kind: .show,
            title: title,
            originalTitle: title,
            year: 1992,
            description: "A journey down the meridian.",
            posterUrl: "https://example.invalid/show.jpg",
            backdropUrl: nil,
            genres: ["Documentary"],
            runtimeMinutes: nil,
            tmdbRating: 88,
            fileId: nil,
            seasonCount: seasonCount,
            episodeCount: episodeCount
        )
    }

    /// Someone a title credits, with no portrait.
    public static func credited(
        id: String = "person-1",
        name: String = "Orson Welles",
        roles: [String] = ["Harry Lime"]
    ) -> CreditedPerson {
        CreditedPerson(personId: id, name: name, profileUrl: nil, roles: roles)
    }

    /// A person with no portrait, credited in the cast of one film.
    public static func person(
        id: String = "person-1",
        name: String = "Orson Welles",
        crew: [CreditedTitle] = []
    ) -> PersonDetail {
        PersonDetail(
            id: id,
            name: name,
            profileUrl: nil,
            cast: [
                CreditedTitle(
                    id: "movie-1",
                    kind: .movie,
                    title: "The Third Man",
                    year: 1949,
                    posterUrl: nil,
                    roles: ["Harry Lime"]
                )
            ],
            crew: crew
        )
    }

    /// A collection with no picture of its own.
    public static func collection(
        id: String = "collection-1",
        name: String = "The Vienna Collection",
        movies: [MediaSummary] = [Fixtures.movie()]
    ) -> CollectionDetail {
        CollectionDetail(
            id: id,
            name: name,
            posterUrl: nil,
            backdropUrl: nil,
            movies: movies
        )
    }

    /// One episode of a show.
    public static func episode(
        id: String = "episode-1",
        number: UInt32 = 1,
        fileId: String? = "file-1",
        played: Bool = false,
        startPositionSecs: Double = 0
    ) -> EpisodeSummary {
        EpisodeSummary(
            id: id,
            episodeNumber: number,
            title: "Cold Start",
            description: nil,
            thumbnailUrl: nil,
            airDate: nil,
            durationSecs: 3000,
            fileId: fileId,
            played: played,
            startPositionSecs: startPositionSecs
        )
    }

    /// One season of a show.
    public static func season(
        id: String = "season-1",
        number: UInt32 = 1,
        episodes: [EpisodeSummary]
    ) -> SeasonSummary {
        SeasonSummary(
            seasonNumber: number,
            posterUrl: nil,
            episodeRuntimeMinutes: 50,
            genres: [],
            episodes: episodes,
            id: id
        )
    }

    /// One page of catalogue results.
    public static func page(_ items: [MediaSummary], hasNextPage: Bool = false) -> MediaPage {
        MediaPage(
            items: items,
            endCursor: items.last?.id,
            hasNextPage: hasNextPage
        )
    }

    /// A playable source.
    public static func source(
        fileId: String = "file-1",
        container: String? = "mkv",
        videoCodec: String? = "h264",
        width: UInt32? = 1920,
        height: UInt32? = 1080,
        sizeBytes: UInt64 = 4_000_000_000,
        audioLanguages: [String] = ["eng"],
        requiredBps: UInt64? = nil
    ) -> MediaSourceView {
        MediaSourceView(
            fileId: fileId,
            sizeBytes: sizeBytes,
            durationSecs: 6240,
            container: container,
            mimeType: "video/x-matroska",
            videoCodec: videoCodec,
            width: width,
            height: height,
            bitRate: 8_000_000,
            hdrFormat: nil,
            audioTracks: audioLanguages.enumerated().map { index, language in
                AudioTrackView(
                    codec: "aac",
                    language: language,
                    channels: 6,
                    isDefault: index == 0
                )
            },
            streamUrl: "https://beam.invalid/v1/files/\(fileId)/stream",
            downloadUrl: "https://beam.invalid/v1/files/\(fileId)/download",
            requiredBps: requiredBps
        )
    }

    /// A selection that resolved to hardware decoding.
    public static func selection(
        source: MediaSourceView? = nil,
        rejected: [RejectedSource] = [],
        reason: SelectionReason = .highest
    ) -> SourceSelection {
        SourceSelection(
            source: source ?? Self.source(),
            playability: .hardware,
            audioTrackIndex: 0,
            reason: reason,
            rejected: rejected
        )
    }

    /// A source the device cannot play, with the reason. The detail is the
    /// text the snapshot references were recorded with.
    public static func rejection(
        fileId: String = "file-2"
    ) -> RejectedSource {
        RejectedSource(
            fileId: fileId,
            reason: .videoCodecUnsupported,
            cause: .videoCodecUnsupported(codec: "VC1"),
            detail: "This device cannot decode VC-1"
        )
    }

    /// A part-watched title.
    public static func continueWatching(
        mediaId: String = "movie-1",
        positionSecs: Double = 1200,
        durationSecs: Double? = 6240
    ) -> ContinueWatchingEntry {
        ContinueWatchingEntry(
            mediaId: mediaId,
            episodeId: nil,
            fileId: "file-\(mediaId)",
            kind: .movie,
            positionSecs: positionSecs,
            durationSecs: durationSecs,
            progressFraction: durationSecs.map { positionSecs / $0 },
            updatedAtUnix: 1_700_000_000,
            media: movie(id: mediaId),
            episode: nil
        )
    }

    /// A watched title.
    public static func historyEntry(
        mediaId: String = "movie-1",
        completed: Bool = false
    ) -> HistoryEntry {
        HistoryEntry(
            mediaId: mediaId,
            episodeId: nil,
            fileId: "file-\(mediaId)",
            kind: .movie,
            positionSecs: completed ? 6240 : 900,
            durationSecs: 6240,
            progressFraction: completed ? 1 : 900 / 6240,
            completed: completed,
            updatedAtUnix: 1_700_000_000,
            media: movie(id: mediaId),
            episode: nil
        )
    }

    /// A library.
    public static func library(
        id: String = "library-1",
        name: String = "Films",
        size: UInt32 = 412
    ) -> LibrarySummary {
        LibrarySummary(
            id: id,
            name: name,
            description: "Everything on the NAS",
            size: size,
            lastScanFileCount: size,
            lastScanStartedAtUnix: 1_700_000_000,
            lastScanFinishedAtUnix: 1_700_000_600
        )
    }

    /// A registered server, signed in.
    public static func server(
        id: String = "server-1",
        isActive: Bool = true
    ) -> ServerSummary {
        ServerSummary(
            id: id,
            displayName: "Home",
            baseUrl: "https://beam.invalid",
            state: .authenticated(
                user: UserSummary(
                    id: "user-1",
                    displayName: "Viewer",
                    email: "viewer@example.invalid",
                    isAdmin: false,
                    avatarUrl: nil
                )
            ),
            isActive: isActive
        )
    }

    /// What to transfer for a download: `parts`, or the one file, and the
    /// subtitle files named by `subtitles` beside the first.
    public static func downloadPlan(
        fileId: String = "file-1",
        serverId: String = "server-1",
        parts: [String]? = nil,
        subtitles: [String] = []
    ) -> DownloadPlan {
        let parts = parts ?? [fileId]
        return DownloadPlan(
            serverId: serverId,
            titleId: "movie-1",
            fileId: fileId,
            episodeId: nil,
            parts: parts.enumerated().map { index, part in
                DownloadPart(
                    fileId: part,
                    partNumber: parts.count > 1 ? UInt32(index + 1) : nil,
                    downloadUrl: "https://\(serverId).invalid/v1/files/\(part)/download",
                    sizeBytes: nil,
                    durationSecs: nil
                )
            },
            subtitles: subtitles.map { sidecar in
                DownloadSubtitle(
                    sidecarId: sidecar,
                    partFileId: parts[0],
                    url: "https://\(serverId).invalid/v1/files/\(parts[0])/subtitles/\(sidecar)",
                    codec: "subrip",
                    language: "eng",
                    title: nil,
                    isDefault: false,
                    isForced: false,
                    isHearingImpaired: false
                )
            }
        )
    }

    /// What a viewer asks to download.
    public static func downloadRequest(fileId: String = "file-1") -> DownloadRequest {
        DownloadRequest(
            mediaId: "movie-1",
            episodeId: nil,
            fileId: fileId,
            title: "The Third Man",
            subtitle: nil,
            artworkPath: nil
        )
    }

    /// A download just queued.
    public static func download(
        _ request: DownloadRequest = downloadRequest(),
        plan: DownloadPlan = downloadPlan()
    ) -> DownloadRecord {
        DownloadRecord(
            fileId: request.fileId,
            mediaId: request.mediaId,
            episodeId: request.episodeId,
            serverId: plan.serverId,
            title: request.title,
            subtitle: request.subtitle,
            artworkPath: request.artworkPath,
            state: .queued,
            downloadedBytes: 0,
            totalBytes: nil,
            progress: nil,
            failureMessage: nil,
            plan: plan
        )
    }

    /// One part of a playback plan.
    public static func part(
        fileId: String,
        durationSecs: Double? = 3000,
        sidecarSubtitles: [SubtitleTrackView] = []
    ) -> PlaybackPart {
        PlaybackPart(
            fileId: fileId,
            url: "https://beam.invalid/v1/files/\(fileId)/stream",
            durationSecs: durationSecs,
            sidecarSubtitles: sidecarSubtitles
        )
    }

    /// A plan over `parts`, starting in the one at `startPartIndex`.
    public static func plan(parts: [PlaybackPart], startPartIndex: UInt32 = 0) -> PlaybackPlan {
        PlaybackPlan(
            parts: parts,
            startPartIndex: startPartIndex,
            headers: ["Cookie": "beam_session=opaque"],
            trustedFingerprints: [],
            pinnedHost: "beam.invalid",
            baseUrl: "https://beam.invalid"
        )
    }

    /// A subtitle file beside a media file.
    public static func sidecarSubtitle(
        sidecarId: String = "sidecar-1",
        codec: String = "subrip",
        language: String? = "eng",
        title: String? = nil,
        isForced: Bool = false,
        isHearingImpaired: Bool = false,
        url: String? = "https://beam.invalid/v1/files/file-1/subtitles/sidecar-1",
        webvttUrl: String? = "https://beam.invalid/v1/files/file-1/subtitles/sidecar-1/webvtt"
    ) -> SubtitleTrackView {
        SubtitleTrackView(
            origin: .sidecar,
            index: nil,
            sidecarId: sidecarId,
            codec: codec,
            language: language,
            title: title,
            isDefault: false,
            isForced: isForced,
            isHearingImpaired: isHearingImpaired,
            isText: webvttUrl != nil,
            url: url,
            webvttUrl: webvttUrl
        )
    }

    /// What a drain of the progress queue answers. By default nothing is left.
    public static func drain(retryInSecs: UInt64? = nil) -> ProgressDrain {
        ProgressDrain(
            sent: 0,
            pending: retryInSecs == nil ? 0 : 1,
            retryInSecs: retryInSecs,
            expiredServerIds: []
        )
    }

    /// A code to approve in a browser.
    public static func devicePrompt(userCode: String = "WDJB-MJHT") -> DeviceLoginPrompt {
        DeviceLoginPrompt(
            deviceHandle: "handle-1",
            userCode: userCode,
            verificationUri: "https://id.example.com/device",
            verificationUriComplete: nil,
            expiresInSecs: 600,
            intervalSecs: 5
        )
    }

    /// An operator's playback telemetry, with something in every section.
    public static func playbackTelemetry(enabled: Bool = true) -> PlaybackTelemetrySummary {
        PlaybackTelemetrySummary(
            enabled: enabled,
            from: "2026-11-28",
            to: "2026-12-27",
            retentionDays: 365,
            started: 96,
            failed: 4,
            rebuffers: 7,
            rebufferTotalMs: 21_000,
            sourceSwitches: 2,
            byVideoCodec: [
                FailureRateRow(label: "hevc", started: 46, failed: 4, failureRate: 0.08)
            ],
            byAudioCodec: [FailureRateRow(label: "aac", started: 96, failed: 4, failureRate: 0.04)],
            byClient: [
                FailureRateRow(label: "apple_ios", started: 96, failed: 4, failureRate: 0.04)
            ],
            rebufferHistogram: [RebufferBucketRow(bucket: .from1To3Secs, count: 7)],
            switches: [
                SourceSwitchRow(
                    clientKind: "apple_ios",
                    trigger: .auto,
                    fromHeightClass: "uhd",
                    toHeightClass: "fhd",
                    count: 2
                )
            ]
        )
    }
}
