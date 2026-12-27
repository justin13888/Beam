import BeamCore
import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamAppShell
@testable import BeamPlayback

/// Whose downloads go when a server is removed, and which certificates the rest
/// still accept.
@MainActor
@Suite("Download coordinator")
struct DownloadCoordinatorTests {
    private static let home = "https://home.invalid"
    private static let cabin = "https://cabin.invalid"

    private let playback = FakePlaybackRepository()
    private let servers = FakeServerRepository()

    /// Run `body` over a directory that is deleted afterwards.
    private func withDirectory(_ body: (URL) async throws -> Void) async throws {
        let directory = FileManager.default.temporaryDirectory
            .appending(path: "beam-downloads-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: directory) }
        try await body(directory)
    }

    /// A coordinator whose transfers start and never move.
    private func makeCoordinator(in directory: URL) -> DownloadCoordinator {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StalledURLProtocol.self]
        return DownloadCoordinator(
            playback: playback,
            servers: servers,
            directory: directory,
            sessionConfiguration: configuration
        )
    }

    private func makeApp(downloads: DownloadCoordinator) -> AppModel {
        AppModel(
            services: ServiceContainer(
                servers: servers,
                catalog: FakeCatalogRepository(),
                playback: playback,
                sessions: FakeSessionRepository(),
                admin: FakeAdminRepository(),
                telemetry: FakeTelemetryRepository(),
                preferences: FakePreferencesRepository()
            ),
            downloads: downloads
        )
    }

    /// Download `fileId` from `server`, as far as its bytes being on disk.
    private func download(
        _ fileId: String,
        from server: String,
        with coordinator: DownloadCoordinator,
        in directory: URL
    ) throws {
        playback.setServer(url: server)
        coordinator.enqueue(fileId: fileId, title: fileId, subtitle: nil, sizeBytes: nil)
        try Data("film".utf8).write(to: directory.appending(path: fileId))
    }

    @Test("removing a server deletes its downloads and leaves another's")
    func onlyItsOwnDownloadsGo() async throws {
        try await withDirectory { directory in
            let before = makeCoordinator(in: directory)
            try download("film-1", from: Self.home, with: before, in: directory)
            try download("film-2", from: Self.cabin, with: before, in: directory)
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            _ = try await servers.addServer(baseURL: Self.cabin, displayName: nil)

            // Relaunched, so what a download came from was read back from disk.
            let downloads = makeCoordinator(in: directory)
            let app = makeApp(downloads: downloads)
            await app.start()
            try await app.remove(home)

            #expect(try servers.listServers().map(\.baseUrl) == [Self.cabin])
            #expect(downloads.records.map(\.fileId) == ["film-2"])
            #expect(downloads.localURL(for: "film-2") != nil)
            let left = directory.appending(path: "film-1").path
            #expect(!FileManager.default.fileExists(atPath: left))
            #expect(makeCoordinator(in: directory).records.map(\.fileId) == ["film-2"])
        }
    }

    @Test("a transfer still running goes with its server")
    func unfinishedDownloadGoes() async throws {
        try await withDirectory { directory in
            let downloads = makeCoordinator(in: directory)
            playback.setServer(url: Self.home)
            downloads.enqueue(fileId: "film-1", title: "Film", subtitle: nil, sizeBytes: nil)
            #expect(downloads.records.map(\.fileId) == ["film-1"])

            downloads.removeDownloads(fromServerAt: Self.home)

            #expect(downloads.records.isEmpty)
        }
    }

    @Test("downloads go even when the server could not be erased")
    func failedRemovalStillDropsDownloads() async throws {
        try await withDirectory { directory in
            let downloads = makeCoordinator(in: directory)
            try download("film-1", from: Self.home, with: downloads, in: directory)
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            servers.failRemoving(with: BeamFailure(message: "The keychain is locked"))

            await #expect(throws: BeamFailure.self) {
                try await makeApp(downloads: downloads).remove(home)
            }

            #expect(downloads.records.isEmpty)
        }
    }

    @Test("after a relaunch, transfers accept what the viewer accepts for each server left")
    func trustFollowsTheRegistry() async throws {
        try await withDirectory { directory in
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            let cabin = try await servers.addServer(baseURL: Self.cabin, displayName: nil)
            try await servers.trustCertificate(serverId: home.id, fingerprint: "AA")
            try await servers.trustCertificate(serverId: cabin.id, fingerprint: "BB")
            let before = makeCoordinator(in: directory)
            for (fileId, server) in [("film-1", Self.home), ("film-2", Self.cabin)] {
                playback.setServer(url: server)
                before.enqueue(fileId: fileId, title: fileId, subtitle: nil, sizeBytes: nil)
            }

            // Relaunched, and nothing downloaded since.
            let downloads = makeCoordinator(in: directory)
            let app = makeApp(downloads: downloads)
            await app.start()
            #expect(downloads.trust.fingerprints(acceptedFor: "home.invalid") == ["AA"])
            try await app.remove(home)

            #expect(downloads.records.map(\.fileId) == ["film-2"])
            #expect(downloads.trust.fingerprints(acceptedFor: "cabin.invalid") == ["BB"])
            #expect(downloads.trust.fingerprints(acceptedFor: "home.invalid").isEmpty)
        }
    }

    /// Leave a finished download as one was before it recorded its server.
    private func writeOlderDownload(in directory: URL) throws {
        let older = #"{"film-1":{"fileId":"film-1","title":"Film","fileName":"download"}}"#
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try Data(older.utf8).write(to: directory.appending(path: "downloads.json"))
        try Data("film".utf8).write(to: directory.appending(path: "film-1"))
    }

    @Test("a download that names no server belongs to the only one there is")
    func olderDownloadGoesWithTheOnlyServer() async throws {
        try await withDirectory { directory in
            try writeOlderDownload(in: directory)
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            await makeApp(downloads: makeCoordinator(in: directory)).start()

            // That launch settled it, so a server added since changes nothing.
            _ = try await servers.addServer(baseURL: Self.cabin, displayName: nil)
            let downloads = makeCoordinator(in: directory)
            let app = makeApp(downloads: downloads)
            await app.start()
            try await app.remove(home)

            #expect(downloads.records.isEmpty)
        }
    }

    @Test("a download that could be either server's outlives both")
    func olderDownloadOfUnknownSourceStays() async throws {
        try await withDirectory { directory in
            try writeOlderDownload(in: directory)
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            let cabin = try await servers.addServer(baseURL: Self.cabin, displayName: nil)
            let before = makeApp(downloads: makeCoordinator(in: directory))
            await before.start()
            try await before.remove(home)

            // Relaunched with one server left, which it need not have come from.
            let downloads = makeCoordinator(in: directory)
            let app = makeApp(downloads: downloads)
            await app.start()
            try await app.remove(cabin)

            #expect(downloads.records.map(\.fileId) == ["film-1"])
            #expect(downloads.localURL(for: "film-1") != nil)
        }
    }
}

/// Accepts every request and never answers it.
private final class StalledURLProtocol: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {}
    override func stopLoading() {}
}
