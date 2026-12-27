import BeamCore
import BeamFFI
import BeamTesting
import Foundation
import Testing

@testable import BeamAppShell
@testable import BeamPlayback

/// What a download fetches, and what is left of it after a pause, a failure, a
/// relaunch and the removal of its server.
@MainActor
@Suite("Download coordinator")
struct DownloadCoordinatorTests {
    private static let home = "https://home.invalid"
    private static let cabin = "https://cabin.invalid"

    private let store = FakeDownloadRepository()
    private let servers = FakeServerRepository()

    /// One launch of the app: its coordinator, and the system's side of it.
    private struct Launch {
        let coordinator: DownloadCoordinator
        let session: FakeDownloadSession

        @MainActor var states: [DownloadState] { coordinator.records.map(\.state) }
    }

    /// Run `body` over a directory that is deleted afterwards.
    private func withFiles(_ body: (DownloadFiles) async throws -> Void) async throws {
        let directory = FileManager.default.temporaryDirectory
            .appending(path: "beam-downloads-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: directory) }
        try await body(DownloadFiles(directory: directory))
    }

    /// Launch the app, over whatever the system kept going since `last`.
    private func launch(
        _ files: DownloadFiles,
        after last: Launch? = nil,
        allowsCellular: Bool = false
    ) -> Launch {
        let session = last?.session.relaunched() ?? FakeDownloadSession(files: files)
        return Launch(
            coordinator: DownloadCoordinator(
                downloads: store,
                servers: servers,
                allowsCellular: allowsCellular,
                files: files,
                session: session
            ),
            session: session
        )
    }

    private func makeApp(_ launch: Launch) -> AppModel {
        AppModel(
            services: ServiceContainer(
                servers: servers,
                catalog: FakeCatalogRepository(),
                playback: FakePlaybackRepository(),
                sessions: FakeSessionRepository(),
                admin: FakeAdminRepository(),
                telemetry: FakeTelemetryRepository(),
                downloads: store,
                preferences: FakePreferencesRepository()
            ),
            downloads: launch.coordinator
        )
    }

    // MARK: - What is fetched

    @Test("a download is every part and subtitle file of its plan, and done once all are here")
    func wholePlanIsFetched() async throws {
        try await withFiles { files in
            let plan = Fixtures.downloadPlan(parts: ["file-1", "file-2"], subtitles: ["sub-1"])
            store.setPlan(plan, for: "file-1")
            let app = launch(files)

            await app.coordinator.enqueue(Fixtures.downloadRequest())

            #expect(
                app.session.begun.map { $0.request?.url?.absoluteString }
                    == plan.parts.map(\.downloadUrl) + plan.subtitles.map(\.url)
            )
            #expect(
                app.session.begun.allSatisfy {
                    $0.request?.value(forHTTPHeaderField: "Cookie") == "beam_session=server-1"
                }
            )
            try app.session.finish("file-1")
            try app.session.finish("file-2")
            await eventually { app.coordinator.localURL(for: "file-2") != nil }
            await settle()
            #expect(app.states == [.downloading])

            try app.session.finish("sub-1")
            await eventually { app.states == [.completed] }
        }
    }

    @Test("asking for a download twice fetches it once")
    func enqueuingTwiceFetchesOnce() async throws {
        try await withFiles { files in
            let app = launch(files)

            await app.coordinator.enqueue(Fixtures.downloadRequest())
            await app.coordinator.enqueue(Fixtures.downloadRequest())

            #expect(app.session.begun.count == 1)
            #expect(app.coordinator.records.count == 1)
        }
    }

    @Test("a download uses a metered network only where the viewer allows it")
    func cellularFollowsThePreference() async throws {
        try await withFiles { files in
            let app = launch(files)

            await app.coordinator.enqueue(Fixtures.downloadRequest())
            app.coordinator.setAllowsCellular(true)
            await app.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-2"))

            #expect(app.session.begun.map { $0.request?.allowsCellularAccess } == [false, true])
        }
    }

    @Test("a download that cannot be planned says why, and leaves nothing behind")
    func failedEnqueueIsSaid() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.restore()
            store.fail(with: BeamFailure(message: "No server selected."))

            await app.coordinator.enqueue(Fixtures.downloadRequest())

            #expect(app.coordinator.failureMessage == "No server selected.")
            #expect(app.coordinator.records.isEmpty)
            #expect(app.session.begun.isEmpty)
        }
    }

    @Test("the core is told of progress in steps, not of every packet")
    func progressIsReportedInSteps() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            app.session.receive(1, of: 1_000_000_000, for: "file-1")
            await eventually { app.states == [.downloading] }
            let before = store.reportCount()

            for bytes in 2..<100 {
                app.session.receive(UInt64(bytes), of: 1_000_000_000, for: "file-1")
            }
            app.session.receive(500_000_000, of: 1_000_000_000, for: "file-1")

            await eventually { app.coordinator.records.first?.downloadedBytes == 500_000_000 }
            #expect(store.reportCount() == before + 1)
        }
    }

    @Test("what the core could not record goes with the next report")
    func unrecordedReportsAreSentAgain() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            store.failReporting(with: BeamFailure(message: "The keychain is locked"))
            try app.session.finish("file-1")
            await settle()
            #expect(app.states == [.queued])
            store.failReporting(with: nil)

            await app.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-2"))

            #expect(app.states == [.completed, .queued])
        }
    }

    // MARK: - Stopping and carrying on

    @Test("a pause keeps what to continue from, and a relaunch continues from it")
    func pauseSurvivesARelaunch() async throws {
        try await withFiles { files in
            let before = launch(files)
            await before.coordinator.enqueue(Fixtures.downloadRequest())
            before.session.receive(400, of: 1000, for: "file-1")
            await eventually { before.states == [.downloading] }
            before.session.resumeDataByItem["file-1"] = Data("from 400".utf8)

            await before.coordinator.pause(fileId: "file-1")

            #expect(before.states == [.paused])
            #expect(before.coordinator.records.first?.downloadedBytes == 400)
            #expect(before.session.underWay.isEmpty)
            #expect(files.resumeData(for: "file-1") == Data("from 400".utf8))

            let after = launch(files, after: before)
            await after.coordinator.restore()
            #expect(after.states == [.paused])
            await after.coordinator.resume(fileId: "file-1")

            #expect(after.session.begun.last?.resumeData == Data("from 400".utf8))
            #expect(after.session.begun.count == 2)
            // Used once: what it continued from is not what it has now.
            #expect(files.resumeData(for: "file-1") == nil)
        }
    }

    @Test("a failure that leaves something to continue from is continued from it")
    func failureIsContinued() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            app.session.receive(400, of: 1000, for: "file-1")

            app.session.end("file-1", .failed("Offline"), resumeData: Data("from 400".utf8))
            await eventually { app.states == [.failed] }
            #expect(app.coordinator.records.first?.failureMessage == "Offline")
            #expect(app.coordinator.records.first?.downloadedBytes == 400)

            await app.coordinator.resume(fileId: "file-1")
            #expect(app.session.begun.last?.resumeData == Data("from 400".utf8))
            #expect(app.states == [.queued])
        }
    }

    @Test("a pause that leaves nothing to continue from is resumed with a new request")
    func resumeWithoutDataAsksAgain() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            await app.coordinator.pause(fileId: "file-1")
            #expect(app.states == [.paused])

            await app.coordinator.resume(fileId: "file-1")

            #expect(app.session.begun.count == 2)
            #expect(app.session.begun.last?.request != nil)
        }
    }

    @Test(
        "what cannot be continued from is given up for one new request",
        arguments: [DownloadStop.failed("cannot resume"), .refused(status: 401)]
    )
    func unusableResumeDataFallsBack(stop: DownloadStop) async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            app.session.resumeDataByItem["file-1"] = Data("stale".utf8)
            await app.coordinator.pause(fileId: "file-1")
            await app.coordinator.resume(fileId: "file-1")
            #expect(app.session.begun.last?.resumeData != nil)

            app.session.end("file-1", stop)
            await eventually { app.session.begun.count == 3 }
            #expect(app.session.begun.last?.request != nil)
            #expect(app.session.begun.last?.resumeData == nil)

            // And that one failing is the viewer's to retry.
            app.session.end("file-1", stop)
            await eventually { app.states == [.failed] }
            #expect(app.session.begun.count == 3)
        }
    }

    @Test("a retry uses the session of the server the download came from")
    func retryUsesItsOwnServer() async throws {
        try await withFiles { files in
            let app = launch(files)
            store.setServer(id: "server-2")
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            app.session.end("file-1", .refused(status: 401))
            await eventually { app.states == [.failed] }
            store.setServer(id: "server-1")

            store.signOut(serverId: "server-2")
            await app.coordinator.resume(fileId: "file-1")
            #expect(app.coordinator.records.first?.failureMessage == "Sign in to continue.")
            #expect(app.session.begun.count == 1)
            #expect(
                app.session.begun.first?.request?.value(forHTTPHeaderField: "Cookie")
                    == "beam_session=server-2"
            )
        }
    }

    @Test("an item paused mid-download leaves the finished ones alone")
    func onlyWhatIsMissingIsResumed() async throws {
        try await withFiles { files in
            store.setPlan(Fixtures.downloadPlan(parts: ["file-1", "file-2"]), for: "file-1")
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            try app.session.finish("file-1")
            await app.coordinator.pause(fileId: "file-1")
            await app.coordinator.resume(fileId: "file-1")

            #expect(app.session.begun.map(\.itemId) == ["file-1", "file-2", "file-2"])
        }
    }

    // MARK: - Relaunching

    @Test("a relaunch takes up a transfer still running, which can be paused and can finish")
    func runningTransfersAreAdopted() async throws {
        try await withFiles { files in
            store.setPlan(Fixtures.downloadPlan(parts: ["file-1", "file-2"]), for: "file-1")
            let before = launch(files)
            await before.coordinator.enqueue(Fixtures.downloadRequest())

            let after = launch(files, after: before)
            after.session.receive(700, of: 1000, for: "file-1")
            await after.coordinator.restore()

            #expect(after.session.begun.count == 2, "nothing is fetched twice")
            #expect(after.states == [.downloading])
            #expect(after.coordinator.records.first?.downloadedBytes == 700)

            try after.session.finish("file-1")
            after.session.resumeDataByItem["file-2"] = Data("later".utf8)
            await after.coordinator.pause(fileId: "file-1")
            #expect(after.session.underWay.isEmpty)
            #expect(files.resumeData(for: "file-2") == Data("later".utf8))
            await eventually { after.states == [.paused] }

            await after.coordinator.resume(fileId: "file-1")
            try after.session.finish("file-2")
            await eventually { after.states == [.completed] }
        }
    }

    @Test("a transfer that ended while nothing watched is on disk, or can be resumed")
    func endedTransfersAreSettled() async throws {
        try await withFiles { files in
            let before = launch(files)
            await before.coordinator.enqueue(Fixtures.downloadRequest())
            await before.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-2"))
            // The app ended as each did, so the core was told of neither.
            store.failReporting(with: BeamFailure(message: "ended"))
            try before.session.finish("file-1")
            before.session.end("file-2", .cancelled)
            await settle()
            store.failReporting(with: nil)

            let after = launch(files, after: before)
            await after.coordinator.restore()

            #expect(after.states == [.completed, .paused])
        }
    }

    @Test("what the viewer quit the app on is paused, with its place kept")
    func quittingKeepsThePlace() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())

            app.session.end("file-1", .cancelled, resumeData: Data("from 400".utf8))

            await eventually { app.states == [.paused] }
            #expect(files.resumeData(for: "file-1") == Data("from 400".utf8))
        }
    }

    @Test("the system is told the app has caught up only once the core knows")
    func backgroundEventsAreAcknowledged() async throws {
        try await withFiles { files in
            let before = launch(files)
            await before.coordinator.enqueue(Fixtures.downloadRequest())
            let after = launch(files, after: before)
            var stateWhenDone: DownloadState?
            try after.session.finish("file-1")

            after.coordinator.handleBackgroundEvents(
                forSession: BackgroundDownloadSession.identifier
            ) {
                stateWhenDone = after.coordinator.records.first?.state
            }
            await settle()
            #expect(stateWhenDone == nil)

            after.session.catchUp()
            await eventually { stateWhenDone == .completed }
        }
    }

    @Test("records that cannot be read yet cost no transfer")
    func unreadableRecordsAreAskedForAgain() async throws {
        try await withFiles { files in
            let before = launch(files)
            await before.coordinator.enqueue(Fixtures.downloadRequest())
            await before.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-2"))
            store.fail(with: BeamFailure(message: "The keychain is locked"))
            let after = launch(files, after: before)
            await after.coordinator.restore()
            #expect(after.session.underWay == ["file-1", "file-2"])
            try after.session.finish("file-2")
            await settle()

            store.fail(with: nil)
            await after.coordinator.restore()

            #expect(after.states == [.downloading, .completed])
        }
    }

    // MARK: - Removing

    @Test("removing a download as it transfers leaves nothing of it")
    func removalLeavesNothing() async throws {
        try await withFiles { files in
            store.setPlan(
                Fixtures.downloadPlan(parts: ["file-1", "file-2"], subtitles: ["sub-1"]),
                for: "file-1"
            )
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            try app.session.finish("file-1")
            files.keep(Data("place".utf8), for: "file-2")

            await app.coordinator.remove(fileId: "file-1")
            await settle()

            #expect(app.coordinator.records.isEmpty)
            #expect(app.session.underWay.isEmpty)
            #expect(files.url(for: "file-1") == nil)
            #expect(files.resumeData(for: "file-2") == nil)
        }
    }

    @Test("a file that finishes after its download was removed is deleted")
    func lateArrivalIsDeleted() async throws {
        try await withFiles { files in
            let app = launch(files)
            await app.coordinator.enqueue(Fixtures.downloadRequest())
            await app.coordinator.remove(fileId: "file-1")

            // The system had all of it before it heard of the removal.
            try app.session.finishLate("file-1")
            #expect(files.url(for: "file-1") != nil)

            await eventually { files.url(for: "file-1") == nil }
            #expect(app.coordinator.records.isEmpty)
        }
    }

    @Test("removing a server takes its downloads, transfers from before a relaunch included")
    func onlyItsOwnDownloadsGo() async throws {
        try await withFiles { files in
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            let cabin = try await servers.addServer(baseURL: Self.cabin, displayName: nil)
            let before = launch(files)
            store.setServer(id: home.id)
            await before.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-1"))
            await before.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-2"))
            store.setServer(id: cabin.id)
            await before.coordinator.enqueue(Fixtures.downloadRequest(fileId: "file-3"))
            try before.session.finish("file-1")
            await eventually { before.states.first == .completed }

            let after = launch(files, after: before)
            let app = makeApp(after)
            await app.start()
            try await app.remove(home)

            #expect(try servers.listServers().map(\.id) == [cabin.id])
            #expect(after.coordinator.records.map(\.fileId) == ["file-3"])
            #expect(after.session.underWay == ["file-3"])
            #expect(files.url(for: "file-1") == nil)
        }
    }

    @Test("downloads go even when the server could not be erased")
    func failedRemovalStillDropsDownloads() async throws {
        try await withFiles { files in
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            store.setServer(id: home.id)
            let launch = launch(files)
            await launch.coordinator.enqueue(Fixtures.downloadRequest())
            servers.failRemoving(with: BeamFailure(message: "The keychain is locked"))

            await #expect(throws: BeamFailure.self) {
                try await makeApp(launch).remove(home)
            }

            #expect(launch.coordinator.records.isEmpty)
            #expect(launch.session.underWay.isEmpty)
        }
    }

    @Test("transfers accept what the viewer accepts now for each server left")
    func trustFollowsTheRegistry() async throws {
        try await withFiles { files in
            let home = try await servers.addServer(baseURL: Self.home, displayName: nil)
            let cabin = try await servers.addServer(baseURL: Self.cabin, displayName: nil)
            try await servers.trustCertificate(serverId: home.id, fingerprint: "AA")
            try await servers.trustCertificate(serverId: cabin.id, fingerprint: "BB")
            let launch = launch(files)
            let trust = launch.coordinator.trust
            #expect(trust.fingerprints(acceptedFor: "home.invalid") == ["AA"])

            try await makeApp(launch).remove(home)

            #expect(trust.fingerprints(acceptedFor: "cabin.invalid") == ["BB"])
            #expect(trust.fingerprints(acceptedFor: "home.invalid").isEmpty)
        }
    }
}

/// What `URLSession`'s callbacks are taken to mean, and where files go.
@Suite("Download delegate")
struct DownloadDelegateTests {
    private let files = DownloadFiles(
        directory: FileManager.default.temporaryDirectory
            .appending(path: "beam-downloads-\(UUID().uuidString)")
    )

    /// The events `body` causes, given a delegate and a transfer of `film`.
    private func events(
        _ body: (DownloadDelegate, URLSessionDownloadTask) throws -> Void
    ) async throws -> [DownloadEvent] {
        let (events, sink) = AsyncStream.makeStream(of: DownloadEvent.self)
        let delegate = DownloadDelegate(
            files: files,
            trust: DownloadTrust(servers: FakeServerRepository()),
            sink: sink
        )
        let url = try #require(URL(string: "https://beam.invalid/download"))
        let task = URLSession.shared.downloadTask(with: url)
        defer { task.cancel() }
        task.taskDescription = "film"
        try body(delegate, task)
        sink.finish()
        return await events.reduce(into: []) { $0.append($1) }
    }

    private func arrived() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try Data("bytes".utf8).write(to: url)
        return url
    }

    private func response(_ status: Int) throws -> HTTPURLResponse {
        let url = try #require(URL(string: "https://beam.invalid/download"))
        return try #require(
            HTTPURLResponse(
                url: url,
                statusCode: status,
                httpVersion: nil,
                headerFields: ["Content-Disposition": "attachment; filename=\"The Film.mp4\""]
            )
        )
    }

    @Test(
        "a file goes to its place, under an extension the player can read", arguments: [200, 206])
    func fileIsKept(status: Int) async throws {
        defer { try? FileManager.default.removeItem(at: files.directory) }
        let events = try await events { delegate, task in
            delegate.finished(task, response: try response(status), at: try arrived())
        }

        guard case .finished(let transfer) = events.first else {
            Issue.record("it did not finish: \(events)")
            return
        }
        #expect(transfer.itemId == "film")
        #expect(transfer.receivedBytes == 5)
        #expect(files.url(for: "film")?.lastPathComponent == "film.mp4")
    }

    @Test("an error page is not taken for the film")
    func errorPageIsRefused() async throws {
        defer { try? FileManager.default.removeItem(at: files.directory) }
        let events = try await events { delegate, task in
            delegate.finished(task, response: try response(401), at: try arrived())
        }

        guard case .stopped(_, .refused(status: 401), resumeData: nil) = events.first else {
            Issue.record("it was not refused: \(events)")
            return
        }
        #expect(files.url(for: "film") == nil)
    }

    @Test("a failure hands over what it can be continued from")
    func resumeDataIsHandedOver() async throws {
        let place = Data("from 400".utf8)
        let events = try await events { delegate, task in
            for code in [NSURLErrorNetworkConnectionLost, NSURLErrorCancelled] {
                let error = NSError(
                    domain: NSURLErrorDomain,
                    code: code,
                    userInfo: [NSURLSessionDownloadTaskResumeData: place]
                )
                delegate.urlSession(.shared, task: task, didCompleteWithError: error)
            }
        }

        #expect(events.count == 2)
        guard case .stopped(_, .failed, resumeData: place) = events.first,
            case .stopped(_, .cancelled, resumeData: place) = events.last
        else {
            Issue.record("the place was lost: \(events)")
            return
        }
    }

    @Test("an item's name cannot lead outside the downloads")
    func hostileNameStaysInside() throws {
        defer { try? FileManager.default.removeItem(at: files.directory) }

        try files.store(try arrived(), as: "../../film", fileName: "a.mp4/../../b")

        let kept = try #require(files.url(for: "../../film"))
        #expect(kept.deletingLastPathComponent().path == files.directory.path)
    }
}
