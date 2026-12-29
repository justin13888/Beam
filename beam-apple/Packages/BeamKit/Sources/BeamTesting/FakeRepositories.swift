import BeamCore
import BeamFFI
import BeamModel
import Foundation
import os

/// Stateful fakes, one per repository seam.
///
/// Stateful rather than mocked, deliberately: a screen that adds a server and
/// then lists servers should see it, and only a fake that actually holds state
/// can prove that. A canned-expectation mock would let a screen "pass" while
/// never reading back what it wrote. Mirrors the Android fakes in
/// `core/testing`, which keep one `Fake*Repository.kt` file per seam.
///
/// These are scaffolding and never the subject of a test. A test that asserts
/// `FakeCatalogRepository` returns what it was configured with proves nothing
/// about the app.

/// State that can be told to fail.
///
/// Every fake carries the same knob, and honouring it is written once here so
/// no fake can silently forget to -- which would leave that repository's error
/// branches untestable while looking as if they were covered.
private protocol FailureHolding {
    var failure: BeamFailure? { get }
}

extension FailureHolding {
    /// Throw the configured failure, if there is one.
    func check() throws {
        if let failure { throw failure }
    }
}

/// A `ServerRepository` that remembers what it was told.
public final class FakeServerRepository: ServerRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        /// Announced to every follower whenever it changes, as the core does.
        var servers: [ServerSummary] = [] {
            didSet {
                guard servers != oldValue else { return }
                for follower in followers { follower.yield(servers) }
            }
        }
        var followers: [AsyncStream<[ServerSummary]>.Continuation] = []
        var devicePrompt: DeviceLoginPrompt?
        var deviceFailure: BeamFailure?
        var deviceDecisions: [String: AsyncStream<BeamFailure?>.Continuation] = [:]
        var trusted: [String: Set<String>] = [:]
        var failure: BeamFailure?
        var completedCookies: [String: String] = [:]
        var signsInThroughBrowser = false
        var awaitingBrowser: String?
        var presented: CertificateDetails?
        var trustFailure: BeamFailure?
        var removalFailure: BeamFailure?

        /// Refuse a server whose certificate nobody has trusted, as a real
        /// handshake does.
        func handshake(serverId: String) throws {
            guard let presented,
                trusted[serverId]?.contains(presented.sha256Fingerprint) != true
            else { return }
            throw BeamFailure(
                message: "untrusted certificate",
                untrustedCertificate: presented,
                untrustedHost: "beam.example.com"
            )
        }

        /// Move `serverId` to another session state.
        mutating func move(serverId: String, to session: SessionState) {
            servers = servers.map { server in
                guard server.id == serverId else { return server }
                return ServerSummary(
                    id: server.id,
                    displayName: server.displayName,
                    baseUrl: server.baseUrl,
                    state: session,
                    isActive: server.isActive
                )
            }
        }

        /// Record `serverId` as signed in.
        mutating func signIn(serverId: String) -> UserSummary {
            let user = UserSummary(
                id: "user-1",
                displayName: "Viewer",
                email: "viewer@example.invalid",
                isAdmin: false,
                avatarUrl: nil
            )
            move(serverId: serverId, to: .authenticated(user: user))
            return user
        }
    }

    /// What the system browser is opened with.
    public static let browserURL = "https://beam.example.com/v1/auth/login?app_challenge=c"
    /// The one link that finishes the sign-in it began.
    public static let browserLink = "net.justinchung.beam://sign-in?code=right"

    /// An empty registry.
    public init(servers: [ServerSummary] = []) {
        state.withLock { $0.servers = servers }
    }

    /// Make every call fail with `failure`, or `nil` to stop failing.
    ///
    /// The knob exists so the error branches -- an unreachable server, an
    /// expired session, a locked keystore -- are reachable from a test rather
    /// than only from a broken network (NFR-205).
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    /// Whether the server is new enough to sign in through the system browser.
    public func setSignsInThroughBrowser(_ value: Bool) {
        state.withLock { $0.signsInThroughBrowser = value }
    }

    /// Present `certificate`, which the device does not trust, on every server.
    public func present(_ certificate: CertificateDetails?) {
        state.withLock { $0.presented = certificate }
    }

    /// Make only storing a trusted certificate fail, or `nil` to stop failing.
    ///
    /// Apart from `fail(with:)`, whose failure would also stop the sign-in that
    /// follows, and so hide a caller that ignored this one.
    public func failTrusting(with failure: BeamFailure?) {
        state.withLock { $0.trustFailure = failure }
    }

    /// Make only removing a server fail, or `nil` to stop failing. The server
    /// then stays, as one that could not be erased from storage does.
    public func failRemoving(with failure: BeamFailure?) {
        state.withLock { $0.removalFailure = failure }
    }

    /// Have the server refuse the session, as it does once one runs out.
    public func expireSession(serverId: String) {
        state.withLock { $0.move(serverId: serverId, to: .expired) }
    }

    /// Offer sign-in with a code, which `prompt` holds, or refuse to begin one
    /// with `failure`.
    public func setDeviceLogin(_ prompt: DeviceLoginPrompt?, failure: BeamFailure? = nil) {
        state.withLock {
            $0.devicePrompt = prompt
            $0.deviceFailure = failure
        }
    }

    /// The viewer approves the code being waited on for `serverId`, or the wait
    /// ends with `failure`.
    public func decideDeviceLogin(serverId: String, failure: BeamFailure? = nil) {
        state.withLock { state in
            _ = state.deviceDecisions[serverId]?.yield(failure)
        }
    }

    /// Whether an approval is being waited for.
    public func isAwaitingDeviceLogin(serverId: String) -> Bool {
        state.withLock { $0.deviceDecisions[serverId] != nil }
    }

    /// The cookie `completeLogin` was handed, if any.
    public func capturedCookie(serverId: String) -> String? {
        state.withLock { $0.completedCookies[serverId] }
    }

    public func restore() async throws -> [ServerSummary] {
        try state.withLock {
            try $0.check(); return $0.servers
        }
    }

    public func listServers() throws -> [ServerSummary] {
        try state.withLock {
            try $0.check(); return $0.servers
        }
    }

    public func serverUpdates() -> AsyncStream<[ServerSummary]> {
        let (updates, follower) = AsyncStream.makeStream(of: [ServerSummary].self)
        state.withLock { state in
            follower.yield(state.servers)
            state.followers.append(follower)
        }
        return updates
    }

    public func startDeviceLogin(serverId: String) async throws -> DeviceLoginPrompt {
        try state.withLock { state in
            try state.check()
            try state.handshake(serverId: serverId)
            guard let prompt = state.devicePrompt else {
                throw state.deviceFailure ?? BeamFailure(message: "no device login")
            }
            return prompt
        }
    }

    public func awaitDeviceLogin(
        serverId: String,
        prompt: DeviceLoginPrompt
    ) async throws -> UserSummary {
        let (decisions, decide) = AsyncStream.makeStream(of: BeamFailure?.self)
        state.withLock { $0.deviceDecisions[serverId] = decide }
        // Not cut short by cancelling the task, as the core's wait is not.
        let decision = await Task { await decisions.first { _ in true } }.value
        if let failure = decision ?? nil { throw failure }
        return state.withLock { $0.signIn(serverId: serverId) }
    }

    /// Add a server under its origin, as the core does: `beam.example.com` is
    /// stored as `https://beam.example.com`, so a caller cannot find it again
    /// by the address that was typed.
    public func addServer(baseURL: String, displayName: String?) async throws -> ServerSummary {
        let origin = try Self.origin(of: baseURL)
        return try state.withLock { state in
            try state.check()
            if let existing = state.servers.first(where: { $0.baseUrl == origin }) {
                return existing
            }
            let summary = ServerSummary(
                id: "server-\(state.servers.count + 1)",
                displayName: displayName ?? origin,
                baseUrl: origin,
                state: .loggedOut,
                isActive: state.servers.isEmpty
            )
            state.servers.append(summary)
            return summary
        }
    }

    private static func origin(of address: String) throws -> String {
        let candidate = address.contains("://") ? address : "https://\(address)"
        guard var components = URLComponents(string: candidate) else {
            throw BeamFailure(message: "That does not look like an address")
        }
        components.path = ""
        components.query = nil
        components.fragment = nil
        guard let origin = components.string else {
            throw BeamFailure(message: "That does not look like an address")
        }
        return origin
    }

    public func selectServer(id serverId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.servers = state.servers.map { server in
                ServerSummary(
                    id: server.id,
                    displayName: server.displayName,
                    baseUrl: server.baseUrl,
                    state: server.state,
                    isActive: server.id == serverId
                )
            }
        }
    }

    public func removeServer(id serverId: String) async throws {
        try state.withLock { state in
            try state.check()
            if let failure = state.removalFailure { throw failure }
            state.servers.removeAll { $0.id == serverId }
            state.trusted.removeValue(forKey: serverId)
        }
    }

    public func probe(serverId: String) async throws {
        try state.withLock { state in
            try state.check()
            try state.handshake(serverId: serverId)
        }
    }

    public func startBrowserLogin(serverId: String) async throws -> String? {
        try state.withLock { state in
            try state.check()
            try state.handshake(serverId: serverId)
            guard state.signsInThroughBrowser else { return nil }
            state.awaitingBrowser = serverId
            return Self.browserURL
        }
    }

    public func completeBrowserLogin(link: String) async throws -> BrowserSignIn? {
        try state.withLock { state in
            try state.check()
            guard link.hasPrefix("net.justinchung.beam://sign-in?code="),
                let serverId = state.awaitingBrowser
            else { return nil }
            guard link == Self.browserLink else {
                throw BeamFailure(message: "Unknown, already-used, or expired sign-in")
            }
            state.awaitingBrowser = nil
            return BrowserSignIn(serverId: serverId, user: state.signIn(serverId: serverId))
        }
    }

    public func loginURL(serverId: String) throws -> String {
        try state.withLock { state in
            try state.check()
            guard let server = state.servers.first(where: { $0.id == serverId }) else {
                throw BeamFailure(message: "unknown server", requiresSignIn: true)
            }
            return "\(server.baseUrl)/v1/auth/login?redirect=/"
        }
    }

    public func completeLogin(serverId: String, sessionCookie: String) async throws -> UserSummary {
        try state.withLock { state in
            try state.check()
            state.completedCookies[serverId] = sessionCookie
            return state.signIn(serverId: serverId)
        }
    }

    public func logout(serverId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.move(serverId: serverId, to: .loggedOut)
        }
    }

    public func sessionState(serverId: String) throws -> SessionState {
        try state.withLock { state in
            try state.check()
            return state.servers.first { $0.id == serverId }?.state ?? .loggedOut
        }
    }

    public func trustCertificate(serverId: String, fingerprint: String) async throws {
        try state.withLock { state in
            try state.check()
            if let failure = state.trustFailure { throw failure }
            state.trusted[serverId, default: []].insert(fingerprint)
        }
    }

    public func forgetCertificates(serverId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.trusted[serverId] = []
        }
    }

    public func trustedCertificates(serverId: String) throws -> [String] {
        try state.withLock { state in
            try state.check()
            return Array(state.trusted[serverId] ?? [])
        }
    }
}

/// A `CatalogRepository` over an in-memory catalogue.
public final class FakeCatalogRepository: CatalogRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        var items: [MediaSummary] = []
        var details: [String: MediaDetail] = [:]
        var collections: [CollectionDetail] = []
        var people: [PersonDetail] = []
        var peoplePageSize = Int.max
        var peopleQueries: [String?] = []
        var libraries: [LibrarySummary] = []
        var files: [String: [LibraryFileSummary]] = [:]
        var genres: [String] = []
        var languages = MediaLanguages(audio: [], subtitle: [])
        var languageLibraries: [String?] = []
        var upNext: EpisodeSummary?
        var failure: BeamFailure?
        var lastQuery: BrowseQuery?
    }

    /// A catalogue holding `items`.
    public init(items: [MediaSummary] = [], libraries: [LibrarySummary] = []) {
        state.withLock {
            $0.items = items
            $0.libraries = libraries
            $0.genres = Array(Set(items.flatMap(\.genres))).sorted()
        }
    }

    /// Make every call fail.
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    /// Provide the languages `languages` answers with.
    public func setLanguages(_ languages: MediaLanguages) {
        state.withLock { $0.languages = languages }
    }

    /// The library each `languages` call named, in order.
    public func languageLibraries() -> [String?] {
        state.withLock { $0.languageLibraries }
    }

    /// Provide the detail returned for `mediaId`.
    public func setDetail(_ detail: MediaDetail, for mediaId: String) {
        state.withLock { $0.details[mediaId] = detail }
    }

    /// Provide the collections there are.
    public func setCollections(_ collections: [CollectionDetail]) {
        state.withLock { $0.collections = collections }
    }

    /// Provide the people there are, at most `pageSize` to a page.
    public func setPeople(_ people: [PersonDetail], pageSize: Int = .max) {
        state.withLock {
            $0.people = people
            $0.peoplePageSize = pageSize
        }
    }

    /// The query of every `people` call, in order.
    public func peopleQueries() -> [String?] {
        state.withLock { $0.peopleQueries }
    }

    /// Provide the next episode `upNext` should resolve to.
    public func setUpNext(_ episode: EpisodeSummary?) {
        state.withLock { $0.upNext = episode }
    }

    /// The query the last `browse` was given.
    ///
    /// Lets a test assert what the screen actually asked for -- the debounce
    /// interval, the page size, the filters -- rather than only what came back.
    public func lastQuery() -> BrowseQuery? {
        state.withLock { $0.lastQuery }
    }

    public func browse(query: BrowseQuery) async throws -> MediaPage {
        try state.withLock { state in
            try state.check()
            state.lastQuery = query
            var items = state.items
            if let search = query.query, !search.isEmpty {
                items = items.filter { $0.title.localizedCaseInsensitiveContains(search) }
            }
            if let genre = query.genre {
                items = items.filter { $0.genres.contains(genre) }
            }
            return Fixtures.page(items)
        }
    }

    public func detail(mediaId: String) async throws -> MediaDetail {
        try state.withLock { state in
            try state.check()
            guard let detail = state.details[mediaId] else {
                throw BeamFailure(message: "not found")
            }
            return detail
        }
    }

    public func collections(first: UInt32, after: String?) async throws -> CollectionPage {
        try state.withLock { state in
            try state.check()
            let items = state.collections.map {
                CollectionSummary(
                    id: $0.id,
                    name: $0.name,
                    posterUrl: $0.posterUrl,
                    movieCount: UInt32($0.movies.count)
                )
            }
            return CollectionPage(items: items, endCursor: nil, hasNextPage: false)
        }
    }

    public func collection(id collectionId: String) async throws -> CollectionDetail {
        try state.withLock { state in
            try state.check()
            guard let found = state.collections.first(where: { $0.id == collectionId }) else {
                throw Self.missing
            }
            return found
        }
    }

    public func people(query: String?, first: UInt32, after: String?) async throws -> PersonPage {
        try state.withLock { state in
            state.peopleQueries.append(query)
            try state.check()
            let found = state.people.filter { person in
                query.map { person.name.localizedCaseInsensitiveContains($0) } ?? true
            }
            let start = after.flatMap { cursor in found.firstIndex { $0.id == cursor } }
            let rest = found.dropFirst(start.map { $0 + 1 } ?? 0)
            let page = rest.prefix(state.peoplePageSize)
            return PersonPage(
                items: page.map {
                    PersonSummary(id: $0.id, name: $0.name, profileUrl: $0.profileUrl)
                },
                endCursor: page.last?.id,
                hasNextPage: page.count < rest.count
            )
        }
    }

    public func person(id personId: String) async throws -> PersonDetail {
        try state.withLock { state in
            try state.check()
            guard let found = state.people.first(where: { $0.id == personId }) else {
                throw Self.missing
            }
            return found
        }
    }

    /// The core's 404 as `BeamFailure.from` flattens it.
    private static var missing: BeamFailure {
        .from(BeamError.NotFound(detail: "not found", code: "about:blank"))
    }

    public func genres() async throws -> [String] {
        try state.withLock {
            try $0.check(); return $0.genres
        }
    }

    public func languages(libraryId: String?) async throws -> MediaLanguages {
        try state.withLock {
            $0.languageLibraries.append(libraryId)
            try $0.check()
            return $0.languages
        }
    }

    public func upNext(showId: String, currentEpisodeId: String) async throws -> EpisodeSummary? {
        try state.withLock {
            try $0.check(); return $0.upNext
        }
    }

    public func libraries() async throws -> [LibrarySummary] {
        try state.withLock {
            try $0.check(); return $0.libraries
        }
    }

    public func library(id libraryId: String) async throws -> LibrarySummary {
        try state.withLock { state in
            try state.check()
            guard let library = state.libraries.first(where: { $0.id == libraryId }) else {
                throw BeamFailure(message: "not found")
            }
            return library
        }
    }

    public func libraryFiles(libraryId: String) async throws -> [LibraryFileSummary] {
        try state.withLock {
            try $0.check(); return $0.files[libraryId] ?? []
        }
    }
}

/// A `PlaybackRepository` that records what it was told.
public final class FakePlaybackRepository: PlaybackRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        var sources: [String: [MediaSourceView]] = [:]
        var selection: SourceSelection?
        var selectionFailure: BeamFailure?
        var linkSelection: SourceSelection?
        var selectionsAsked: [(mediaId: String, linkBps: UInt64?)] = []
        var rememberedSpeed: UInt64?
        var oldSpeed: UInt64?
        var measurableSpeed: UInt64?
        var speedsAsked: [(network: String, mayMeasure: Bool)] = []
        var whileTimingLink: (@MainActor @Sendable () async -> Void)?
        var isReachable = true
        var reachabilityAsked = 0
        var continueWatching: [ContinueWatchingEntry] = []
        var history: [HistoryEntry] = []
        var reports: [(fileId: String, position: Double, forced: Bool)] = []
        var profile: DeviceProfile?
        var plans: [String: PlaybackPlan] = [:]
        var downloadedPlans: [String: PlaybackPlan] = [:]
        var grantsMedia = false
        var granted: [String] = []
        var planned: [(titleId: String?, fileId: String)] = []
        var whilePlanning: (@MainActor @Sendable () -> Void)?
        var downgrades: [String: SourceSelection] = [:]
        var downgradesAsked: [String] = []
        var watched: [(id: String, watched: Bool)] = []
        var drains: [Result<ProgressDrain, BeamFailure>] = []
        var drainCount = 0
        var serverURL = "https://beam.invalid"
        var sessionCookie = "beam_session=opaque"
        var failure: BeamFailure?
    }

    /// A repository with nothing in it.
    public init(
        continueWatching: [ContinueWatchingEntry] = [],
        history: [HistoryEntry] = []
    ) {
        state.withLock {
            $0.continueWatching = continueWatching
            $0.history = history
        }
    }

    /// Make every call fail.
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    /// Make the server at `url`, an origin, the one being played from.
    public func setServer(url: String) {
        state.withLock { $0.serverURL = url }
    }

    /// Sign in to the server again, which replaces its session `cookie`.
    public func setSession(cookie: String) {
        state.withLock { $0.sessionCookie = cookie }
    }

    /// Provide the sources returned for `mediaId`.
    public func setSources(_ sources: [MediaSourceView], for mediaId: String) {
        state.withLock { $0.sources[mediaId] = sources }
    }

    /// Provide the selection `selectSource` should return.
    public func setSelection(_ selection: SourceSelection?) {
        state.withLock { $0.selection = selection }
    }

    /// Make `selectSource` fail as the core does when nothing plays.
    ///
    /// The core raises `NotFound` with its first rejection's detail; this
    /// throws that error flattened the way `BeamRepositories` flattens it, so
    /// a screen sees exactly what production hands it.
    public func failSelection(rejection detail: String) {
        state.withLock {
            $0.selection = nil
            $0.selectionFailure = BeamFailure.from(
                BeamError.NotFound(detail: detail, code: "about:blank")
            )
        }
    }

    /// Every progress report made, in order.
    public func reports() -> [(fileId: String, position: Double, forced: Bool)] {
        state.withLock { $0.reports }
    }

    /// The profile the app pushed at launch.
    public func deviceProfile() -> DeviceProfile? {
        state.withLock { $0.profile }
    }

    public func setDeviceProfile(_ profile: DeviceProfile) {
        state.withLock { $0.profile = profile }
    }

    public func sources(mediaId: String) async throws -> [MediaSourceView] {
        try state.withLock {
            try $0.check(); return $0.sources[mediaId] ?? []
        }
    }

    /// The speed of the link: what a measurement would find, what one found
    /// lately, and what one found too long ago for a first play to go by.
    public func setLinkSpeed(
        measurable: UInt64?,
        remembered: UInt64? = nil,
        old: UInt64? = nil
    ) {
        state.withLock {
            $0.measurableSpeed = measurable
            $0.rememberedSpeed = remembered
            $0.oldSpeed = old
        }
    }

    /// Do `work` while each speed is being found, before it is answered.
    public func setWhileTimingLink(_ work: @escaping @MainActor @Sendable () async -> Void) {
        state.withLock { $0.whileTimingLink = work }
    }

    /// Every speed asked for, in order.
    public func speedsAsked() -> [(network: String, mayMeasure: Bool)] {
        state.withLock { $0.speedsAsked }
    }

    public func linkSpeed(network: String, mayMeasure: Bool) async -> UInt64? {
        if let work = state.withLock({ $0.whileTimingLink }) { await work() }
        return state.withLock { state in
            state.speedsAsked.append((network, mayMeasure))
            if state.rememberedSpeed == nil, mayMeasure {
                state.rememberedSpeed = state.measurableSpeed
            }
            return state.rememberedSpeed
        }
    }

    public func linkSpeedWhilePlaying(network: String) async -> UInt64? {
        state.withLock { state in
            state.speedsAsked.append((network, false))
            return state.rememberedSpeed ?? state.oldSpeed
        }
    }

    /// Whether the server answers.
    public func setReachable(_ isReachable: Bool) {
        state.withLock { $0.isReachable = isReachable }
    }

    /// How many times the server was asked whether it is there.
    public func reachabilityAsked() -> Int {
        state.withLock { $0.reachabilityAsked }
    }

    public func isServerReachable() async -> Bool {
        state.withLock { state in
            state.reachabilityAsked += 1
            return state.isReachable
        }
    }

    /// Provide the selection for a link whose speed is known, where it is
    /// another than without it.
    public func setLinkSelection(_ selection: SourceSelection?) {
        state.withLock { $0.linkSelection = selection }
    }

    /// Every selection asked for, in order.
    public func selectionsAsked() -> [(mediaId: String, linkBps: UInt64?)] {
        state.withLock { $0.selectionsAsked }
    }

    public func selectSource(
        mediaId: String,
        policy: QualityPolicy,
        linkBps: UInt64?
    ) async throws -> SourceSelection {
        try state.withLock { state in
            try state.check()
            state.selectionsAsked.append((mediaId, linkBps))
            let fitting = linkBps == nil ? nil : state.linkSelection
            guard var selection = fitting ?? state.selection else {
                throw state.selectionFailure ?? BeamFailure(message: "no playable source")
            }
            selection.linkBps = linkBps
            return selection
        }
    }

    /// Provide the plan for `fileId`; any other file is planned on its own.
    public func setPlan(_ plan: PlaybackPlan, for fileId: String) {
        state.withLock { $0.plans[fileId] = plan }
    }

    /// Provide the plan of the download holding `fileId`. It is answered even
    /// while every other call fails, as the core reads it off the device.
    public func setDownloadedPlan(_ plan: PlaybackPlan, for fileId: String) {
        state.withLock { $0.downloadedPlans[fileId] = plan }
    }

    /// Do `work` while each plan is being made, before it is answered.
    public func setWhilePlanning(_ work: @escaping @MainActor @Sendable () -> Void) {
        state.withLock { $0.whilePlanning = work }
    }

    /// Every plan asked for, in order.
    public func plannedFiles() -> [(titleId: String?, fileId: String)] {
        state.withLock { $0.planned }
    }

    /// Provide the smaller source to leave `fileId` for.
    public func setDowngrade(_ selection: SourceSelection, from fileId: String) {
        state.withLock { $0.downgrades[fileId] = selection }
    }

    /// Every file a smaller source was asked for, in order.
    public func downgradesAsked() -> [String] {
        state.withLock { $0.downgradesAsked }
    }

    /// Everything marked, in order.
    public func markedWatched() -> [(id: String, watched: Bool)] {
        state.withLock { $0.watched }
    }

    /// What the next drains answer, in order. Once they are used up, a drain
    /// answers that nothing is left.
    public func queueDrains(_ drains: [Result<ProgressDrain, BeamFailure>]) {
        state.withLock { $0.drains.append(contentsOf: drains) }
    }

    /// How many times the queue was drained.
    public func drainCount() -> Int {
        state.withLock { $0.drainCount }
    }

    public func playbackPlan(titleId: String?, fileId: String) async throws -> PlaybackPlan {
        if let work = state.withLock({ $0.whilePlanning }) { await work() }
        return try state.withLock { state in
            try state.check()
            state.planned.append((titleId, fileId))
            return state.plans[fileId]
                ?? Fixtures.plan(parts: [Fixtures.part(fileId: fileId, durationSecs: nil)])
        }
    }

    public func downloadedPlaybackPlan(fileId: String) async throws -> PlaybackPlan? {
        state.withLock { $0.downloadedPlans[fileId] }
    }

    /// Whether links are given out. Without them, a player falls back to the
    /// session, as against a server that cannot be asked.
    public func setGrantsMedia(_ grantsMedia: Bool) {
        state.withLock { $0.grantsMedia = grantsMedia }
    }

    /// Every file a link was given out for, in order.
    public func granted() -> [String] {
        state.withLock { $0.granted }
    }

    public func mediaGrant(fileId: String) async throws -> MediaGrant {
        try state.withLock { state in
            try state.check()
            guard state.grantsMedia else { throw BeamFailure(message: "No link for this file.") }
            state.granted.append(fileId)
            let file = "https://beam.invalid/v1/files/\(fileId)"
            let grant = "grant=grant-\(state.granted.count)"
            return MediaGrant(
                streamUrl: "\(file)/stream?\(grant)",
                downloadUrl: "\(file)/download?\(grant)",
                expiresAtUnix: 14_400
            )
        }
    }

    public func downgradeSource(
        titleId: String,
        currentFileId: String
    ) async throws -> SourceSelection? {
        try state.withLock { state in
            try state.check()
            state.downgradesAsked.append(currentFileId)
            return state.downgrades[currentFileId]
        }
    }

    public func serverHTTPConfig() throws -> ServerHttpConfig {
        try state.withLock { state in
            try state.check()
            return ServerHttpConfig(
                baseUrl: state.serverURL,
                headers: ["Cookie": state.sessionCookie],
                trustedFingerprints: [],
                host: URL(string: state.serverURL)?.host() ?? ""
            )
        }
    }

    public func reportProgress(
        fileId: String,
        positionSeconds: Double,
        durationSeconds: Double?,
        force: Bool
    ) async throws -> ProgressOutcome {
        try state.withLock { state in
            try state.check()
            state.reports.append((fileId, positionSeconds, force))
            return .sent(positionSecs: positionSeconds)
        }
    }

    public func drainProgress() async throws -> ProgressDrain {
        try state.withLock { state in
            state.drainCount += 1
            guard !state.drains.isEmpty else { return Fixtures.drain() }
            return try state.drains.removeFirst().get()
        }
    }

    public func setWatched(_ watched: Bool, id: String) async throws {
        try state.withLock { state in
            try state.check()
            state.watched.append((id, watched))
        }
    }

    public func continueWatching(limit: UInt32?) async throws -> [ContinueWatchingEntry] {
        try state.withLock {
            try $0.check(); return $0.continueWatching
        }
    }

    /// Pages over the list; the fake's cursor is the index a page ends at.
    public func history(first: UInt32?, after: String?) async throws -> HistoryPage {
        try state.withLock { state in
            try state.check()
            let start = after.flatMap { Int($0) } ?? 0
            let end = min(state.history.count, start + Int(first ?? 50))
            let slice = start < end ? Array(state.history[start..<end]) : []
            return HistoryPage(
                items: slice,
                total: UInt64(state.history.count),
                endCursor: slice.isEmpty ? nil : String(end),
                hasNextPage: end < state.history.count
            )
        }
    }
}

/// A `DownloadRepository` that keeps its records, as the core does.
///
/// Shared between coordinators in a test, it is what a relaunch reads back.
public final class FakeDownloadRepository: DownloadRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        var serverId = "server-1"
        var plans: [String: DownloadPlan] = [:]
        var downloads: [(record: DownloadRecord, transfers: [String: TransferReport])] = []
        var signedOut: Set<String> = []
        var failure: BeamFailure?
        var reportFailure: BeamFailure?
        var reportCount = 0
    }

    /// No downloads.
    public init() {}

    /// Make every call fail, or `nil` to stop failing.
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    /// Make only recording what became of an item fail, or `nil` to stop.
    public func failReporting(with failure: BeamFailure?) {
        state.withLock { $0.reportFailure = failure }
    }

    /// Make `serverId` the one downloads are queued on.
    public func setServer(id serverId: String) {
        state.withLock { $0.serverId = serverId }
    }

    /// End the session with `serverId`.
    public func signOut(serverId: String) {
        state.withLock { _ = $0.signedOut.insert(serverId) }
    }

    /// Provide the plan for `fileId`; any other file is planned on its own.
    public func setPlan(_ plan: DownloadPlan, for fileId: String) {
        state.withLock { $0.plans[fileId] = plan }
    }

    /// How many times transfers were reported.
    public func reportCount() -> Int {
        state.withLock { $0.reportCount }
    }

    public func enqueueDownload(_ request: DownloadRequest) async throws -> DownloadRecord {
        try state.withLock { state in
            try state.check()
            if let held = state.downloads.first(where: { $0.record.fileId == request.fileId }) {
                return held.record
            }
            let record = Fixtures.download(
                request,
                plan: state.plans[request.fileId]
                    ?? Fixtures.downloadPlan(fileId: request.fileId, serverId: state.serverId)
            )
            state.downloads.append((record, [:]))
            return record
        }
    }

    public func downloads() async throws -> [DownloadRecord] {
        try state.withLock { state in
            try state.check()
            return state.downloads.map(\.record)
        }
    }

    public func reportTransfers(_ reports: [TransferReport]) async throws -> [DownloadRecord] {
        try state.withLock { state in
            try state.check()
            if let failure = state.reportFailure { throw failure }
            state.reportCount += 1
            for report in reports {
                for index in state.downloads.indices {
                    let plan = state.downloads[index].record.plan
                    guard Self.items(of: plan).contains(report.itemId) else { continue }
                    state.downloads[index].transfers[report.itemId] = report
                    state.downloads[index].record = Self.record(
                        state.downloads[index].record,
                        after: state.downloads[index].transfers
                    )
                }
            }
            return state.downloads.map(\.record)
        }
    }

    public func removeDownload(fileId: String) async throws -> DownloadRecord? {
        try state.withLock { state in
            try state.check()
            guard let index = state.downloads.firstIndex(where: { $0.record.fileId == fileId })
            else { return nil }
            return state.downloads.remove(at: index).record
        }
    }

    public func removeDownloads(serverId: String) async throws -> [DownloadRecord] {
        try state.withLock { state in
            try state.check()
            let removed = state.downloads.map(\.record).filter { $0.serverId == serverId }
            state.downloads.removeAll { $0.record.serverId == serverId }
            return removed
        }
    }

    public func downloadConfig(serverId: String) throws -> ServerHttpConfig {
        try state.withLock { state in
            try state.check()
            if state.signedOut.contains(serverId) {
                throw BeamFailure(message: "Sign in to continue.", requiresSignIn: true)
            }
            return ServerHttpConfig(
                baseUrl: "https://\(serverId).invalid",
                headers: ["Cookie": "beam_session=\(serverId)"],
                trustedFingerprints: [],
                host: "\(serverId).invalid"
            )
        }
    }

    private static func items(of plan: DownloadPlan) -> [String] {
        plan.parts.map(\.fileId) + plan.subtitles.map(\.sidecarId)
    }

    /// `record` once its items have reported `transfers`, by the core's rules.
    private static func record(
        _ record: DownloadRecord,
        after transfers: [String: TransferReport]
    ) -> DownloadRecord {
        let states = items(of: record.plan).map { transfers[$0]?.state ?? .queued }
        let blocking: [DownloadState] = [.failed, .paused, .waitingForNetwork]
        var updated = record
        if let state = blocking.first(where: states.contains) {
            updated.state = state
        } else if states.allSatisfy({ $0 == .completed }) {
            updated.state = .completed
        } else {
            updated.state = states.allSatisfy { $0 == .queued } ? .queued : .downloading
        }
        updated.downloadedBytes = record.plan.parts.reduce(0) { sum, part in
            sum + (transfers[part.fileId]?.downloadedBytes ?? 0)
        }
        updated.failureMessage = transfers.values.compactMap(\.failureMessage).first
        return updated
    }
}

/// A `SessionRepository` over an in-memory list.
public final class FakeSessionRepository: SessionRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        var sessions: [DeviceSession] = []
        var failure: BeamFailure?
    }

    /// A repository holding `sessions`.
    public init(sessions: [DeviceSession] = []) {
        state.withLock { $0.sessions = sessions }
    }

    /// Make every call fail.
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    public func sessions() async throws -> [DeviceSession] {
        try state.withLock {
            try $0.check(); return $0.sessions
        }
    }

    public func revoke(sessionId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.sessions.removeAll { $0.id == sessionId }
        }
    }

    public func logoutEverywhere() async throws {
        try state.withLock { state in
            try state.check()
            state.sessions = []
        }
    }
}

/// An `AdminRepository` over in-memory state.
public final class FakeAdminRepository: AdminRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: State())

    private struct State: FailureHolding {
        var status: AdminStatus?
        var users: [AdminUser] = []
        var logs: [AdminLogEntry] = []
        var events: [AdminEvent] = []
        var libraries: [LibrarySummary] = []
        var scanned: [String] = []
        var telemetry: PlaybackTelemetrySummary?
        var telemetryRanges: [String] = []
        var failure: BeamFailure?
    }

    /// A repository with nothing in it.
    public init(status: AdminStatus? = nil, users: [AdminUser] = []) {
        state.withLock {
            $0.status = status
            $0.users = users
        }
    }

    /// Make every call fail. A `.isForbidden` failure is how a
    /// non-administrator is simulated, matching the server's own 403.
    public func fail(with failure: BeamFailure?) {
        state.withLock { $0.failure = failure }
    }

    /// Provide the playback telemetry the server answers.
    public func setTelemetry(_ telemetry: PlaybackTelemetrySummary?) {
        state.withLock { $0.telemetry = telemetry }
    }

    /// The days telemetry was asked for, as `from/to`, in order.
    public func telemetryRanges() -> [String] {
        state.withLock { $0.telemetryRanges }
    }

    /// Which libraries were scanned, in order.
    public func scannedLibraries() -> [String] {
        state.withLock { $0.scanned }
    }

    public func status() async throws -> AdminStatus {
        try state.withLock { state in
            try state.check()
            guard let status = state.status else { throw BeamFailure(message: "no status") }
            return status
        }
    }

    public func users(first: UInt32?, after: String?) async throws -> AdminUserPage {
        try state.withLock { state in
            try state.check()
            return AdminUserPage(
                items: state.users,
                total: UInt64(state.users.count),
                endCursor: nil,
                hasNextPage: false
            )
        }
    }

    public func setUserDisabled(userId: String, disabled: Bool) async throws {
        try state.withLock { (state: inout State) in
            try state.check()
            state.users = state.users.map { user in
                guard user.id == userId else { return user }
                return AdminUser(
                    id: user.id,
                    displayName: user.displayName,
                    email: user.email,
                    avatarUrl: user.avatarUrl,
                    isAdmin: user.isAdmin,
                    disabled: disabled,
                    createdAtUnix: user.createdAtUnix
                )
            }
        }
    }

    public func logs(first: UInt32?, after: String?) async throws -> AdminLogPage {
        try state.withLock {
            try $0.check()
            return AdminLogPage(
                items: $0.logs,
                total: UInt64($0.logs.count),
                endCursor: nil,
                hasNextPage: false
            )
        }
    }

    public func events(limit: UInt32?) async throws -> [AdminEvent] {
        try state.withLock {
            try $0.check(); return $0.events
        }
    }

    public func createLibrary(name: String, rootPath: String) async throws -> LibrarySummary {
        try state.withLock { state in
            try state.check()
            let library = Fixtures.library(
                id: "library-\(state.libraries.count + 1)",
                name: name,
                size: 0
            )
            state.libraries.append(library)
            return library
        }
    }

    public func deleteLibrary(id libraryId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.libraries.removeAll { $0.id == libraryId }
        }
    }

    public func scanLibrary(id libraryId: String) async throws {
        try state.withLock { state in
            try state.check()
            state.scanned.append(libraryId)
        }
    }

    public func refreshMetadata(mediaId: String) async throws {
        try state.withLock { try $0.check() }
    }

    public func health() async throws -> ServerHealth {
        try state.withLock { state in
            try state.check()
            return ServerHealth(
                status: "ok",
                version: "0.1.0",
                uptimeSecs: 3600,
                database: "ok"
            )
        }
    }

    public func playbackTelemetry(
        from: String?,
        to: String?
    ) async throws -> PlaybackTelemetrySummary {
        try state.withLock { state in
            try state.check()
            state.telemetryRanges.append("\(from ?? "")/\(to ?? "")")
            guard let telemetry = state.telemetry else {
                throw BeamFailure(message: "no telemetry")
            }
            return telemetry
        }
    }
}

/// A `TelemetryRepository` that holds what it was told until it is flushed.
public final class FakeTelemetryRepository: TelemetryRepository, @unchecked Sendable {
    /// One thing the player reported.
    public enum Event: Equatable, Sendable {
        /// A first frame.
        case start(fileId: String, audioTrackIndex: UInt32?)
        /// A failure before the first frame.
        case startFailure(fileId: String, cause: StartFailureCause, audioTrackIndex: UInt32?)
        /// A stall after it.
        case rebuffer(fileId: String, durationMs: UInt64)
        /// A move to another source.
        case sourceSwitch(from: String, to: String, trigger: SwitchTrigger)
    }

    private struct State {
        var kind: TelemetryClientKind?
        var events: [Event] = []
        var waiting: UInt32 = 0
        var flushCount = 0
    }

    private let state = OSAllocatedUnfairLock(initialState: State())

    /// A repository with nothing reported, and `waiting` events left over.
    public init(waiting: UInt32 = 0) {
        state.withLock { $0.waiting = waiting }
    }

    /// The kind of client the app said it is.
    public func clientKind() -> TelemetryClientKind? {
        state.withLock { $0.kind }
    }

    /// Everything reported, in order.
    public func events() -> [Event] {
        state.withLock { $0.events }
    }

    /// How many times what was waiting was sent.
    public func flushCount() -> Int {
        state.withLock { $0.flushCount }
    }

    public func setClientKind(_ kind: TelemetryClientKind) {
        state.withLock { $0.kind = kind }
    }

    public func recordStart(fileId: String, audioTrackIndex: UInt32?) throws -> UInt32 {
        record(.start(fileId: fileId, audioTrackIndex: audioTrackIndex))
    }

    public func recordStartFailure(
        fileId: String,
        cause: StartFailureCause,
        audioTrackIndex: UInt32?
    ) throws -> UInt32 {
        record(.startFailure(fileId: fileId, cause: cause, audioTrackIndex: audioTrackIndex))
    }

    public func recordRebuffer(fileId: String, durationMs: UInt64) throws -> UInt32 {
        record(.rebuffer(fileId: fileId, durationMs: durationMs))
    }

    public func recordSourceSwitch(
        fromFileId: String,
        toFileId: String,
        trigger: SwitchTrigger
    ) throws -> UInt32 {
        record(.sourceSwitch(from: fromFileId, to: toFileId, trigger: trigger))
    }

    public func flushTelemetry() async throws -> TelemetryFlush {
        state.withLock { state in
            let sent = state.waiting
            state.waiting = 0
            state.flushCount += 1
            return TelemetryFlush(sent: sent, dropped: 0, pending: 0, disabled: false)
        }
    }

    private func record(_ event: Event) -> UInt32 {
        state.withLock { state in
            state.events.append(event)
            state.waiting += 1
            return state.waiting
        }
    }
}

/// A `PreferencesRepository` that holds preferences in memory.
public final class FakePreferencesRepository: PreferencesRepository, @unchecked Sendable {
    private let state = OSAllocatedUnfairLock(initialState: UserPreferences.default)

    /// A repository starting from `preferences`.
    public init(_ preferences: UserPreferences = .default) {
        state.withLock { $0 = preferences }
    }

    public func load() -> UserPreferences {
        state.withLock { $0 }
    }

    public func save(_ preferences: UserPreferences) {
        state.withLock { $0 = preferences }
    }
}
