import BeamCore
import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamAppShell
@testable import BeamPlayback

/// Whose downloads go when a server is removed.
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

    @Test(
        "a download that names no server belongs to the only one there is",
        arguments: [1, 2]
    )
    func olderDownloads(serversKnown: Int) async throws {
        try await withDirectory { directory in
            // As written before a download recorded its server.
            let older = #"{"film-1":{"fileId":"film-1","title":"Film","fileName":"download"}}"#
            try FileManager.default.createDirectory(
                at: directory,
                withIntermediateDirectories: true
            )
            try Data(older.utf8).write(to: directory.appending(path: "downloads.json"))
            try Data("film".utf8).write(to: directory.appending(path: "film-1"))
            for url in [Self.home, Self.cabin].prefix(serversKnown) {
                _ = try await servers.addServer(baseURL: url, displayName: nil)
            }
            let downloads = makeCoordinator(in: directory)
            let app = makeApp(downloads: downloads)
            await app.start()

            try await app.remove(try #require(try servers.listServers().first))

            // With two servers nobody can say whose it is, so it is kept.
            #expect(downloads.records.isEmpty == (serversKnown == 1))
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
