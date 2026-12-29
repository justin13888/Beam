import BeamCore
import BeamFFI
import BeamModel
import BeamPlayback
import BeamPlayer
import BeamTesting
import Foundation
import Testing

@testable import BeamAppShell

/// What the shell shows as sessions come and go, by the core's announcements
/// alone.
@MainActor
@Suite("App model")
struct AppModelTests {
    private let servers = FakeServerRepository()
    private let telemetry = FakeTelemetryRepository()

    private func makeApp() -> AppModel {
        let downloads = FakeDownloadRepository()
        return AppModel(
            services: ServiceContainer(
                servers: servers,
                catalog: FakeCatalogRepository(),
                playback: FakePlaybackRepository(),
                sessions: FakeSessionRepository(),
                admin: FakeAdminRepository(),
                telemetry: telemetry,
                downloads: downloads,
                preferences: FakePreferencesRepository()
            ),
            downloads: DownloadCoordinator(downloads: downloads, servers: servers)
        )
    }

    private func addServer(_ url: String = "https://home.invalid") async throws -> String {
        try await servers.addServer(baseURL: url, displayName: nil).id
    }

    private func signIn(to id: String) async throws {
        _ = try await servers.completeLogin(serverId: id, sessionCookie: "opaque")
    }

    /// An app signed in to `id`, playing something two screens deep.
    private func watching(
        on id: String
    ) async throws -> (app: AppModel, following: Task<Void, Never>) {
        try await signIn(to: id)
        let app = makeApp()
        await app.start()
        let following = Task { await app.followServers() }
        app.play(PlaybackRequest(fileId: "file-1", title: "Film"))
        #expect(app.isSignedIn)
        return (app, following)
    }

    @Test("launching with a stored session needs no sign-in, and says which client this is")
    func storedSessionIsRestored() async throws {
        let home = try await addServer()
        try await signIn(to: home)
        let app = makeApp()

        await app.start()

        #expect(app.isSignedIn)
        #expect(app.hasRestored)
        #if os(macOS)
        #expect(telemetry.clientKind() == .appleMacos)
        #else
        #expect(telemetry.clientKind() == .appleIos)
        #endif
    }

    @Test("signing in shows the app without any screen saying so")
    func signingInIsAnnounced() async throws {
        let home = try await addServer()
        let app = makeApp()
        await app.start()
        let following = Task { await app.followServers() }
        defer { following.cancel() }
        #expect(!app.isSignedIn)

        try await signIn(to: home)

        await eventually { app.isSignedIn }
    }

    @Test("a session the server refuses asks for a sign-in, and keeps the viewer's place")
    func expiryKeepsThePlace() async throws {
        let home = try await addServer()
        let (app, following) = try await watching(on: home)
        defer { following.cancel() }

        servers.expireSession(serverId: home)
        await eventually { !app.isSignedIn }
        #expect(app.player != nil)

        try await signIn(to: home)
        await eventually { app.isSignedIn }
        #expect(app.player != nil)
    }

    @Test("signing out leaves nothing of the viewer's place")
    func signingOutClearsThePlace() async throws {
        let home = try await addServer()
        let (app, following) = try await watching(on: home)
        defer { following.cancel() }

        try await servers.logout(serverId: home)

        await eventually { !app.isSignedIn }
        #expect(app.player == nil)
    }

    @Test("a place on one server is not carried to another")
    func anotherServerStartsAfresh() async throws {
        let home = try await addServer()
        let cabin = try await addServer("https://cabin.invalid")
        try await servers.selectServer(id: home)
        let (app, following) = try await watching(on: home)
        defer { following.cancel() }

        servers.expireSession(serverId: home)
        await eventually { !app.isSignedIn }
        try await signIn(to: cabin)
        try await servers.selectServer(id: cabin)

        await eventually { app.isSignedIn }
        #expect(app.player == nil)
    }

    @Test("stats left open over one episode are open over the next, and closed ones stay closed")
    func statsFollowTheViewer() throws {
        let app = makeApp()
        app.play(PlaybackRequest(fileId: "file-1", mediaId: "show-1", title: "Pole to Pole"))
        let first = try #require(app.player)
        let watching = app.playerModel(for: first)
        #expect(!watching.isStatsOpen)

        watching.isStatsOpen = true
        app.playNext(
            Fixtures.episode(id: "episode-2", number: 2, fileId: "file-2"),
            after: first,
            isStatsOpen: watching.isStatsOpen
        )

        let second = try #require(app.player)
        #expect(second.request.fileId == "file-2")
        #expect(second.request.episodeId == "episode-2")
        #expect(second.request.mediaId == "show-1")
        let next = app.playerModel(for: second)
        #expect(next.isStatsOpen)

        next.isStatsOpen = false
        app.playNext(
            Fixtures.episode(id: "episode-3", number: 3, fileId: "file-3"),
            after: second,
            isStatsOpen: next.isStatsOpen
        )

        let third = try #require(app.player)
        #expect(third.request.fileId == "file-3")
        #expect(!app.playerModel(for: third).isStatsOpen)
    }
}
