import BeamFFI
import BeamModel
import Foundation

// The seams every screen talks to, mirroring `Repositories.kt`.
//
// Screens depend on these protocols and never on `BeamClient`, so a view model
// can be driven by a stateful fake from `BeamTesting` with no server, no
// network and no session. Every method throws `BeamFailure` rather than the
// generated `BeamError`, so the "what do I show, can I retry, must they sign
// in" decision is made once here instead of in ten view models.

/// The registry of servers this device knows, and the session on each.
public protocol ServerRepository: Sendable {
    /// Every known server, reading the registry from storage the first time.
    func restore() async throws -> [ServerSummary]
    /// The server list as it stands, then again each time the core announces
    /// that it or a session in it changed.
    func serverUpdates() -> AsyncStream<[ServerSummary]>
    /// Every known server.
    func listServers() throws -> [ServerSummary]
    /// Add a server, or return the existing entry for the same origin.
    func addServer(baseURL: String, displayName: String?) async throws -> ServerSummary
    /// Make `serverId` the one subsequent calls act on.
    func selectServer(id serverId: String) async throws
    /// Forget a server, its session and its trusted certificates.
    func removeServer(id serverId: String) async throws
    /// Ask the server whether it can be reached, so that a certificate it is
    /// not trusted for is reported before a web view, which cannot, meets it.
    func probe(serverId: String) async throws
    /// Begin signing in through the system browser: the URL to open in it, or
    /// `nil` when the server is too old for that.
    func startBrowserLogin(serverId: String) async throws -> String?
    /// Finish with the link the system browser came back with, or `nil` when
    /// there is nothing to finish.
    func completeBrowserLogin(link: String) async throws -> BrowserSignIn?
    /// Begin signing in with a code the viewer approves in any browser
    /// (ADR-0017): the code, and where to approve it.
    func startDeviceLogin(serverId: String) async throws -> DeviceLoginPrompt
    /// Wait for the viewer to approve `prompt`. The core does the polling, and
    /// goes on until the code is approved, refused or expired: cancelling the
    /// task that waits does not stop it.
    func awaitDeviceLogin(serverId: String, prompt: DeviceLoginPrompt) async throws -> UserSummary
    /// The URL to open in a web view to begin signing in, where the system
    /// browser cannot be used.
    func loginURL(serverId: String) throws -> String
    /// Hand the cookie lifted from the web view to the core, which verifies it.
    func completeLogin(serverId: String, sessionCookie: String) async throws -> UserSummary
    /// End the session on one server.
    func logout(serverId: String) async throws
    /// The session state for one server.
    func sessionState(serverId: String) throws -> SessionState
    /// Accept one certificate, by whole-certificate SHA-256 fingerprint.
    func trustCertificate(serverId: String, fingerprint: String) async throws
    /// Drop every certificate accepted for a server.
    func forgetCertificates(serverId: String) async throws
    /// The fingerprints currently accepted for a server.
    func trustedCertificates(serverId: String) throws -> [String]
}

/// Browsing the catalogue.
public protocol CatalogRepository: Sendable {
    /// One page of the catalogue.
    func browse(query: BrowseQuery) async throws -> MediaPage
    /// One title, with its seasons and episodes where it is a show.
    func detail(mediaId: String) async throws -> MediaDetail
    /// One page of the collections the library's films are in, by name.
    func collections(first: UInt32, after: String?) async throws -> CollectionPage
    /// One collection, with its films in release order.
    func collection(id collectionId: String) async throws -> CollectionDetail
    /// One page of the people the library credits, by name: those `query`
    /// finds, or everyone.
    func people(query: String?, first: UInt32, after: String?) async throws -> PersonPage
    /// One person, with the titles they are credited on.
    func person(id personId: String) async throws -> PersonDetail
    /// Every genre present in the library, for the filter control.
    func genres() async throws -> [String]
    /// The languages the catalogue can be filtered by, or those of one library
    /// alone.
    func languages(libraryId: String?) async throws -> MediaLanguages
    /// The next episode worth playing after `currentEpisodeId`.
    func upNext(showId: String, currentEpisodeId: String) async throws -> EpisodeSummary?
    /// Every library.
    func libraries() async throws -> [LibrarySummary]
    /// One library.
    func library(id libraryId: String) async throws -> LibrarySummary
    /// The files indexed into one library.
    func libraryFiles(libraryId: String) async throws -> [LibraryFileSummary]
}

/// Choosing what to play, playing it, and recording that it was played.
public protocol PlaybackRepository: Sendable {
    /// Tell the core what this device can decode. Called once at launch and
    /// again whenever the software-decode preference changes.
    func setDeviceProfile(_ profile: DeviceProfile)
    /// Every file behind a title, playable or not.
    func sources(mediaId: String) async throws -> [MediaSourceView]
    /// The speed of the link to the server over `network`, in bits per second:
    /// the one lately measured or, where `mayMeasure` allows it, one measured
    /// now, which takes seconds and megabytes. `nil` where there is none.
    func linkSpeed(network: String, mayMeasure: Bool) async -> UInt64?
    /// The speed to choose the next episode by while one plays: the last one
    /// measured on `network`, as measuring now would take from the film.
    func linkSpeedWhilePlaying(network: String) async -> UInt64?
    /// Whether the server answers at all, which it is given seconds to do.
    func isServerReachable() async -> Bool
    /// The core's pick among them, with the reasons the rest were rejected:
    /// for a link of `linkBps`, where that is known.
    func selectSource(
        mediaId: String,
        policy: QualityPolicy,
        linkBps: UInt64?
    ) async throws -> SourceSelection
    /// Every part of the source `fileId` belongs to, in order, with the
    /// credential and pinned certificates the player needs. `titleId` is the
    /// movie or the episode; without it, or when its files cannot be listed,
    /// the plan is the download holding `fileId`, or else the one file.
    func playbackPlan(titleId: String?, fileId: String) async throws -> PlaybackPlan
    /// The plan of the download holding `fileId`, from its record alone, for
    /// when there is no session or no server; `nil` where none holds it. It
    /// names every item of the download, on this device yet or not.
    func downloadedPlaybackPlan(fileId: String) async throws -> PlaybackPlan?
    /// A smaller file of the same title, or `nil` where this device can play
    /// none.
    func downgradeSource(titleId: String, currentFileId: String) async throws -> SourceSelection?
    /// Links to one file that work for four hours without this session, for a
    /// television or another app to fetch it with (ADR-0022).
    func mediaGrant(fileId: String) async throws -> MediaGrant
    /// The credential and pinned certificates for the active server, for what
    /// is fetched from it beside a file.
    func serverHTTPConfig() throws -> ServerHttpConfig
    /// Report a playback position. The core throttles and queues.
    func reportProgress(
        fileId: String,
        positionSeconds: Double,
        durationSeconds: Double?,
        force: Bool
    ) async throws -> ProgressOutcome
    /// Send every queued position to the server that owns it, whichever is
    /// active. The answer says when another drain is worth running.
    func drainProgress() async throws -> ProgressDrain
    /// Mark a title, a season or an episode watched or unwatched.
    func setWatched(_ watched: Bool, id: String) async throws
    /// Titles this person is part way through.
    func continueWatching(limit: UInt32?) async throws -> [ContinueWatchingEntry]
    /// One page of watch history: `first` rows after the page whose end
    /// cursor is `after`.
    func history(first: UInt32?, after: String?) async throws -> HistoryPage
}

/// What is kept to play offline, on every server at once.
///
/// The core owns what a download is -- its plan, its state, its progress --
/// and keeps the records, so they read the same signed out and with no network.
/// The app transfers the items a plan names and reports back what became of
/// each.
public protocol DownloadRepository: Sendable {
    /// Plan and record a download from the active server. A file already held
    /// answers its record, and records nothing.
    func enqueueDownload(_ request: DownloadRequest) async throws -> DownloadRecord
    /// Every download from every server, oldest first.
    func downloads() async throws -> [DownloadRecord]
    /// Record what became of some items, answering every download as it now
    /// stands. An item no download holds is ignored.
    func reportTransfers(_ reports: [TransferReport]) async throws -> [DownloadRecord]
    /// Forget one download, answering it so its bytes can be deleted.
    func removeDownload(fileId: String) async throws -> DownloadRecord?
    /// Forget every download from one server, answering them.
    func removeDownloads(serverId: String) async throws -> [DownloadRecord]
    /// The session to fetch a download with, whichever server is active.
    func downloadConfig(serverId: String) throws -> ServerHttpConfig
}

/// The signed-in person's own sessions across their devices.
public protocol SessionRepository: Sendable {
    /// Every active session.
    func sessions() async throws -> [DeviceSession]
    /// End one session, on any device.
    func revoke(sessionId: String) async throws
    /// End every session, including this one.
    func logoutEverywhere() async throws
}

/// Operator actions. Guarded by the server, not by hiding the screen: a
/// non-administrator gets a 403, which surfaces as `BeamFailure.isForbidden`.
public protocol AdminRepository: Sendable {
    /// The dashboard snapshot.
    func status() async throws -> AdminStatus
    /// One page of user accounts: `first` of them, after the page whose
    /// `endCursor` is `after`.
    func users(first: UInt32?, after: String?) async throws -> AdminUserPage
    /// Disable or re-enable an account.
    func setUserDisabled(userId: String, disabled: Bool) async throws
    /// One page of the operational log, newest first: `first` lines, after
    /// the page whose `endCursor` is `after`. Its `total` is how many lines
    /// the server holds.
    func logs(first: UInt32?, after: String?) async throws -> AdminLogPage
    /// Recent server events.
    func events(limit: UInt32?) async throws -> [AdminEvent]
    /// Add a library rooted at a path on the server.
    func createLibrary(name: String, rootPath: String) async throws -> LibrarySummary
    /// Remove a library.
    func deleteLibrary(id libraryId: String) async throws
    /// Start a rescan of a library. Returns once the server has accepted it;
    /// the scan itself runs on the server afterwards.
    func scanLibrary(id libraryId: String) async throws
    /// Re-run enrichment for one title.
    func refreshMetadata(mediaId: String) async throws
    /// The server's own health report.
    func health() async throws -> ServerHealth
    /// Playback telemetry for an inclusive range of UTC days, `YYYY-MM-DD`.
    func playbackTelemetry(from: String?, to: String?) async throws -> PlaybackTelemetrySummary
}

/// What the player saw, for the operator's anonymous playback counts.
///
/// The core owns the batching and what the server's answers mean. Each
/// `record` call answers how many events are waiting to be sent.
public protocol TelemetryRepository: Sendable {
    /// Say which kind of client this is, once at launch.
    func setClientKind(_ kind: TelemetryClientKind)
    /// A file's first frame is on screen. `audioTrackIndex` indexes its
    /// source's `audioTracks`.
    func recordStart(fileId: String, audioTrackIndex: UInt32?) throws -> UInt32
    /// A file failed before its first frame.
    func recordStartFailure(
        fileId: String,
        cause: StartFailureCause,
        audioTrackIndex: UInt32?
    ) throws -> UInt32
    /// Playback stalled mid-file.
    func recordRebuffer(fileId: String, durationMs: UInt64) throws -> UInt32
    /// Playback moved from one source of a title to another.
    func recordSourceSwitch(
        fromFileId: String,
        toFileId: String,
        trigger: SwitchTrigger
    ) throws -> UInt32
    /// Send whatever is waiting.
    func flushTelemetry() async throws -> TelemetryFlush
}

/// Local settings, which never leave the device.
public protocol PreferencesRepository: Sendable {
    /// The current preferences.
    func load() -> UserPreferences
    /// Replace them.
    func save(_ preferences: UserPreferences)
}
