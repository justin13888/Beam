import BeamFFI
import BeamModel
import Foundation

/// Every repository, over one `BeamClient`.
///
/// One type rather than one each, because the protocols are views of one
/// object and splitting the adapter would mean as many copies of the same
/// `mapping` helper. The protocols stay separate so a screen declares only the
/// surface it uses and a fake only has to implement that much.
public struct BeamRepositories: ServerRepository, CatalogRepository, PlaybackRepository,
    SessionRepository, AdminRepository, TelemetryRepository, DownloadRepository
{
    private let client: BeamClient
    private let registry = StoredRegistry()
    private let sessionChanges = SessionChanges()

    /// Wrap a client, becoming its session observer.
    public init(client: BeamClient) {
        self.client = client
        client.setSessionObserver(observer: sessionChanges)
    }

    // MARK: - ServerRepository

    public func restore() async throws -> [ServerSummary] {
        try await mapping {
            try await registry.restore { [client] in _ = try await client.restore() }
            return try client.listServers()
        }
    }

    public func serverUpdates() -> AsyncStream<[ServerSummary]> {
        sessionChanges.updates { (try? client.listServers()) ?? [] }
    }

    public func listServers() throws -> [ServerSummary] {
        try mappingSync { try client.listServers() }
    }

    public func addServer(baseURL: String, displayName: String?) async throws -> ServerSummary {
        try await mapping { try await client.addServer(baseUrl: baseURL, displayName: displayName) }
    }

    public func selectServer(id serverId: String) async throws {
        try await mapping { try await client.selectServer(serverId: serverId) }
    }

    public func removeServer(id serverId: String) async throws {
        try await mapping { try await client.removeServer(serverId: serverId) }
    }

    public func probe(serverId: String) async throws {
        try await mapping { try await client.probeServer(serverId: serverId) }
    }

    public func startBrowserLogin(serverId: String) async throws -> String? {
        try await mapping { try await client.startBrowserLogin(serverId: serverId) }
    }

    public func completeBrowserLogin(link: String) async throws -> BrowserSignIn? {
        try await mapping { try await client.completeBrowserLogin(link: link) }
    }

    public func startDeviceLogin(serverId: String) async throws -> DeviceLoginPrompt {
        try await mapping { try await client.startDeviceLogin(serverId: serverId) }
    }

    public func awaitDeviceLogin(
        serverId: String,
        prompt: DeviceLoginPrompt
    ) async throws -> UserSummary {
        try await mapping { try await client.awaitDeviceLogin(serverId: serverId, prompt: prompt) }
    }

    public func loginURL(serverId: String) throws -> String {
        try mappingSync { try client.loginUrl(serverId: serverId) }
    }

    public func completeLogin(serverId: String, sessionCookie: String) async throws -> UserSummary {
        try await mapping {
            try await client.completeLogin(serverId: serverId, sessionCookie: sessionCookie)
        }
    }

    public func logout(serverId: String) async throws {
        try await mapping { try await client.logout(serverId: serverId) }
    }

    public func sessionState(serverId: String) throws -> SessionState {
        try mappingSync { try client.sessionState(serverId: serverId) }
    }

    public func trustCertificate(serverId: String, fingerprint: String) async throws {
        try await mapping {
            try await client.trustCertificate(serverId: serverId, fingerprint: fingerprint)
        }
    }

    public func forgetCertificates(serverId: String) async throws {
        try await mapping { try await client.forgetCertificates(serverId: serverId) }
    }

    public func trustedCertificates(serverId: String) throws -> [String] {
        try mappingSync { try client.trustedCertificates(serverId: serverId) }
    }

    // MARK: - CatalogRepository

    public func browse(query: BrowseQuery) async throws -> MediaPage {
        try await mapping { try await client.browseMedia(query: query) }
    }

    public func detail(mediaId: String) async throws -> MediaDetail {
        try await mapping { try await client.mediaDetail(mediaId: mediaId) }
    }

    public func collections(first: UInt32, after: String?) async throws -> CollectionPage {
        try await mapping { try await client.collections(first: first, after: after) }
    }

    public func collection(id collectionId: String) async throws -> CollectionDetail {
        try await mapping { try await client.collection(collectionId: collectionId) }
    }

    public func people(query: String?, first: UInt32, after: String?) async throws -> PersonPage {
        try await mapping { try await client.people(query: query, first: first, after: after) }
    }

    public func person(id personId: String) async throws -> PersonDetail {
        try await mapping { try await client.person(personId: personId) }
    }

    public func genres() async throws -> [String] {
        try await mapping { try await client.genres() }
    }

    public func languages(libraryId: String?) async throws -> MediaLanguages {
        try await mapping { try await client.mediaLanguages(libraryId: libraryId) }
    }

    public func upNext(showId: String, currentEpisodeId: String) async throws -> EpisodeSummary? {
        try await mapping {
            try await client.upNextInShow(showId: showId, currentEpisodeId: currentEpisodeId)
        }
    }

    public func libraries() async throws -> [LibrarySummary] {
        try await mapping { try await client.libraries() }
    }

    public func library(id libraryId: String) async throws -> LibrarySummary {
        try await mapping { try await client.library(libraryId: libraryId) }
    }

    public func libraryFiles(libraryId: String) async throws -> [LibraryFileSummary] {
        try await mapping { try await client.libraryFiles(libraryId: libraryId) }
    }

    // MARK: - PlaybackRepository

    public func setDeviceProfile(_ profile: DeviceProfile) {
        client.setDeviceProfile(profile: profile)
    }

    public func sources(mediaId: String) async throws -> [MediaSourceView] {
        try await mapping { try await client.mediaSources(mediaId: mediaId) }
    }

    public func linkSpeed(network: String, mayMeasure: Bool) async -> UInt64? {
        await client.linkSpeed(network: network, mayMeasure: mayMeasure)
    }

    public func linkSpeedWhilePlaying(network: String) async -> UInt64? {
        client.linkSpeedWhilePlaying(network: network)
    }

    public func isServerReachable() async -> Bool {
        await client.isServerReachable()
    }

    public func selectSource(
        mediaId: String,
        policy: QualityPolicy,
        linkBps: UInt64?
    ) async throws -> SourceSelection {
        try await mapping {
            try await client.selectPlaybackSource(
                mediaId: mediaId,
                policy: policy,
                linkBps: linkBps
            )
        }
    }

    public func playbackPlan(titleId: String?, fileId: String) async throws -> PlaybackPlan {
        try await mapping { try await client.playbackPlan(titleId: titleId, fileId: fileId) }
    }

    public func downloadedPlaybackPlan(fileId: String) async throws -> PlaybackPlan? {
        try await mapping { try await client.downloadedPlaybackPlan(fileId: fileId) }
    }

    public func mediaGrant(fileId: String) async throws -> MediaGrant {
        try await mapping { try await client.mediaGrant(fileId: fileId) }
    }

    public func downgradeSource(
        titleId: String,
        currentFileId: String
    ) async throws -> SourceSelection? {
        try await mapping {
            try await client.selectDowngradeSource(mediaId: titleId, currentFileId: currentFileId)
        }
    }

    public func serverHTTPConfig() throws -> ServerHttpConfig {
        try mappingSync { try client.serverHttpConfig() }
    }

    public func reportProgress(
        fileId: String,
        positionSeconds: Double,
        durationSeconds: Double?,
        force: Bool
    ) async throws -> ProgressOutcome {
        try await mapping {
            try await client.reportProgress(
                fileId: fileId,
                positionSecs: positionSeconds,
                durationSecs: durationSeconds,
                force: force
            )
        }
    }

    public func drainProgress() async throws -> ProgressDrain {
        try await mapping { try await client.drainProgress() }
    }

    public func setWatched(_ watched: Bool, id: String) async throws {
        try await mapping {
            if watched {
                try await client.markWatched(id: id)
            } else {
                try await client.markUnwatched(id: id)
            }
        }
    }

    public func continueWatching(limit: UInt32?) async throws -> [ContinueWatchingEntry] {
        try await mapping { try await client.continueWatching(limit: limit) }
    }

    public func history(first: UInt32?, after: String?) async throws -> HistoryPage {
        try await mapping { try await client.history(first: first, after: after) }
    }

    // MARK: - DownloadRepository

    public func enqueueDownload(_ request: DownloadRequest) async throws -> DownloadRecord {
        try await mapping { try await client.enqueueDownload(request: request) }
    }

    public func downloads() async throws -> [DownloadRecord] {
        try await mapping { try await client.downloads() }
    }

    public func reportTransfers(_ reports: [TransferReport]) async throws -> [DownloadRecord] {
        try await mapping { try await client.reportDownloadTransfers(reports: reports) }
    }

    public func removeDownload(fileId: String) async throws -> DownloadRecord? {
        try await mapping { try await client.removeDownload(fileId: fileId) }
    }

    public func removeDownloads(serverId: String) async throws -> [DownloadRecord] {
        try await mapping { try await client.removeServerDownloads(serverId: serverId) }
    }

    public func downloadConfig(serverId: String) throws -> ServerHttpConfig {
        try mappingSync { try client.serverHttpConfigFor(serverId: serverId) }
    }

    // MARK: - SessionRepository

    public func sessions() async throws -> [DeviceSession] {
        try await mapping { try await client.sessions() }
    }

    public func revoke(sessionId: String) async throws {
        try await mapping { try await client.revokeSession(sessionId: sessionId) }
    }

    public func logoutEverywhere() async throws {
        try await mapping { try await client.logoutEverywhere() }
    }

    // MARK: - AdminRepository

    public func status() async throws -> AdminStatus {
        try await mapping { try await client.adminStatus() }
    }

    public func users(first: UInt32?, after: String?) async throws -> AdminUserPage {
        try await mapping { try await client.adminUsers(first: first, after: after) }
    }

    public func setUserDisabled(userId: String, disabled: Bool) async throws {
        try await mapping { try await client.setUserDisabled(userId: userId, disabled: disabled) }
    }

    public func logs(first: UInt32?, after: String?) async throws -> AdminLogPage {
        try await mapping { try await client.adminLogs(first: first, after: after) }
    }

    public func events(limit: UInt32?) async throws -> [AdminEvent] {
        try await mapping { try await client.adminEvents(limit: limit) }
    }

    public func createLibrary(name: String, rootPath: String) async throws -> LibrarySummary {
        try await mapping { try await client.createLibrary(name: name, rootPath: rootPath) }
    }

    public func deleteLibrary(id libraryId: String) async throws {
        try await mapping { try await client.deleteLibrary(libraryId: libraryId) }
    }

    public func scanLibrary(id libraryId: String) async throws {
        try await mapping { try await client.scanLibrary(libraryId: libraryId) }
    }

    public func refreshMetadata(mediaId: String) async throws {
        try await mapping { try await client.refreshMediaMetadata(mediaId: mediaId) }
    }

    public func health() async throws -> ServerHealth {
        try await mapping { try await client.health() }
    }

    public func playbackTelemetry(
        from: String?,
        to: String?
    ) async throws -> PlaybackTelemetrySummary {
        try await mapping { try await client.adminPlaybackTelemetry(from: from, to: to) }
    }

    // MARK: - TelemetryRepository

    public func setClientKind(_ kind: TelemetryClientKind) {
        client.setPlaybackClientKind(kind: kind)
    }

    public func recordStart(fileId: String, audioTrackIndex: UInt32?) throws -> UInt32 {
        try mappingSync {
            try client.recordPlaybackStart(fileId: fileId, audioTrackIndex: audioTrackIndex)
        }
    }

    public func recordStartFailure(
        fileId: String,
        cause: StartFailureCause,
        audioTrackIndex: UInt32?
    ) throws -> UInt32 {
        try mappingSync {
            try client.recordPlaybackStartFailure(
                fileId: fileId,
                cause: cause,
                audioTrackIndex: audioTrackIndex
            )
        }
    }

    public func recordRebuffer(fileId: String, durationMs: UInt64) throws -> UInt32 {
        try mappingSync {
            try client.recordPlaybackRebuffer(fileId: fileId, durationMs: durationMs)
        }
    }

    public func recordSourceSwitch(
        fromFileId: String,
        toFileId: String,
        trigger: SwitchTrigger
    ) throws -> UInt32 {
        try mappingSync {
            try client.recordPlaybackSourceSwitch(
                fromFileId: fromFileId,
                toFileId: toFileId,
                trigger: trigger
            )
        }
    }

    public func flushTelemetry() async throws -> TelemetryFlush {
        try await mapping { try await client.flushPlaybackTelemetry() }
    }

    // MARK: - Error mapping

    // Every call goes through one of these two, so a screen can never receive
    // a raw `BeamError`. Doing it at each call site instead would mean one
    // forgotten `catch` is a crash-shaped error message in front of a person.

    private func mapping<T>(_ body: () async throws -> T) async throws -> T {
        do {
            return try await body()
        } catch {
            throw BeamFailure.from(error)
        }
    }

    private func mappingSync<T>(_ body: () throws -> T) throws -> T {
        do {
            return try body()
        } catch {
            throw BeamFailure.from(error)
        }
    }
}
