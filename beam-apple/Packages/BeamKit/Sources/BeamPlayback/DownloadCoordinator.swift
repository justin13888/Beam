import BeamCore
import BeamFFI
import Foundation

/// Offline downloads: the core's records, transferred by `URLSession`.
///
/// The core owns what a download *is* -- its plan, its state and its progress --
/// so this client and the Android one cannot disagree about any of them. What
/// stays here is the transfer. Each item of a download's plan, every part and
/// every subtitle file beside one, is one transfer, and what becomes of it goes
/// back to the core as a report.
///
/// A background session rather than an in-process transfer, because the whole
/// point of a download is that it survives the app being suspended -- iOS will
/// suspend a foreground transfer within seconds of the app leaving the screen,
/// and a film is not a few seconds of transfer.
///
/// Both playback engines accept a `file://` URL, so a completed download plays
/// through exactly the code an online stream does -- an MKV through the
/// sample-buffer engine, an MP4 through `AVPlayer`. That is deliberate:
/// offline playback with its own code path is offline playback that breaks
/// separately.
///
/// One per app, not one per window: the system allows one background session.
@MainActor
@Observable
public final class DownloadCoordinator {
    /// Every download, from every server, oldest first.
    public private(set) var records: [DownloadRecord] = []
    /// Why the last thing asked for could not be done, for an alert.
    public var failureMessage: String?

    let trust: DownloadTrust

    @ObservationIgnored private let downloads: any DownloadRepository
    @ObservationIgnored private let servers: any ServerRepository
    @ObservationIgnored private let files: DownloadFiles
    @ObservationIgnored private let session: any DownloadSession
    @ObservationIgnored private var allowsCellular: Bool

    /// The transfer under way for each item, by its id.
    @ObservationIgnored private var active: [String: Int] = [:]
    /// The transfers begun from what an earlier one left.
    @ObservationIgnored private var continued: Set<Int> = []
    /// What was last reported of each item.
    @ObservationIgnored private var reported: [String: TransferReport] = [:]
    /// Reports the core has yet to accept.
    @ObservationIgnored private var unsent: [String: TransferReport] = [:]

    @ObservationIgnored private var isListening = false
    @ObservationIgnored private var hasAdopted = false
    @ObservationIgnored private var lastWork: Task<Void, Never>?
    /// What to call once the system's news has been dealt with.
    @ObservationIgnored private var whenCaughtUp: [() -> Void] = []

    /// A coordinator writing under Application Support.
    ///
    /// - Parameter servers: the registry whose accepted certificates transfers
    ///   accept.
    public convenience init(
        downloads: any DownloadRepository,
        servers: any ServerRepository,
        allowsCellular: Bool = false
    ) {
        let support = FileManager.default.urls(
            for: .applicationSupportDirectory,
            in: .userDomainMask
        )
        let base = support.first ?? FileManager.default.temporaryDirectory
        let files = DownloadFiles(
            directory: base.appendingPathComponent("Downloads", isDirectory: true)
        )
        self.init(
            downloads: downloads,
            servers: servers,
            allowsCellular: allowsCellular,
            files: files,
            session: BackgroundDownloadSession(files: files, trust: DownloadTrust(servers: servers))
        )
    }

    /// A coordinator whose bytes another session moves, for tests.
    init(
        downloads: any DownloadRepository,
        servers: any ServerRepository,
        allowsCellular: Bool = false,
        files: DownloadFiles,
        session: any DownloadSession
    ) {
        self.downloads = downloads
        self.servers = servers
        self.trust = DownloadTrust(servers: servers)
        self.allowsCellular = allowsCellular
        self.files = files
        self.session = session
    }

    /// Whether transfers may run without Wi-Fi.
    ///
    /// Applied to new transfers only, and one continued after a pause keeps the
    /// answer it began with. The system reads it when a transfer is made, so
    /// changing this cannot reach one already in flight -- which is the honest
    /// behaviour: cancelling someone's half-finished download because they
    /// toggled a switch would lose the bytes.
    public func setAllowsCellular(_ allowed: Bool) {
        allowsCellular = allowed
    }

    /// Read the records back, and take up the transfers that carried on without
    /// the app. Called once at launch.
    public func restore() async {
        await inTurn {}
    }

    /// Take the system's news about transfers that ended while the app was
    /// suspended, and call `completion` once it has been dealt with.
    ///
    /// The system judges how long that takes, and suspends the app again after
    /// `completion`.
    public func handleBackgroundEvents(
        forSession identifier: String,
        completion: @escaping () -> Void
    ) {
        guard identifier == BackgroundDownloadSession.identifier else { return completion() }
        whenCaughtUp.append(completion)
        Task { await restore() }
    }

    /// Download what `request` names from the active server, or carry on with
    /// it where it is already held and stopped.
    public func enqueue(_ request: DownloadRequest) async {
        await inTurn { [self] in
            do {
                let record = try await downloads.enqueueDownload(request)
                if !records.contains(where: { $0.fileId == record.fileId }) {
                    records.append(record)
                }
                await transfer(record)
            } catch {
                failureMessage = BeamFailure.from(error).message
            }
        }
    }

    /// Stop a download, keeping what has arrived.
    public func pause(fileId: String) async {
        await inTurn { [self] in
            guard let record = records.first(where: { $0.fileId == fileId }) else { return }
            var reports: [TransferReport] = []
            for itemId in record.itemIds where active[itemId] != nil {
                let resumeData = await session.pause(itemId: itemId)
                active[itemId] = nil
                // Finished as it was being stopped, which it will say itself.
                if files.url(for: itemId) != nil { continue }
                if let resumeData { files.keep(resumeData, for: itemId) }
                let received = resumeData == nil ? 0 : reported[itemId]?.downloadedBytes ?? 0
                reports.append(stopped(itemId, .paused, receivedBytes: received))
            }
            await report(reports)
        }
    }

    /// Carry on with a paused or failed download.
    public func resume(fileId: String) async {
        await inTurn { [self] in
            guard let record = records.first(where: { $0.fileId == fileId }) else { return }
            await transfer(record)
        }
    }

    /// Stop and forget a download, deleting its bytes.
    public func remove(fileId: String) async {
        await forget { [downloads] in
            try await downloads.removeDownload(fileId: fileId).map { [$0] } ?? []
        }
    }

    /// Stop and forget every download from one server.
    public func removeDownloads(serverId: String) async {
        await forget { [downloads] in try await downloads.removeDownloads(serverId: serverId) }
    }

    /// Where a finished file is, or `nil` when it is not on disk.
    public func localURL(for fileId: String) -> URL? {
        files.url(for: fileId)
    }

    // MARK: - One thing at a time

    /// Do `work` after everything asked for before it.
    ///
    /// Each piece of work waits on the core or on the session part way through.
    /// Done one at a time, a pause cannot find a download half begun, nor a
    /// removal leave a transfer behind that was starting as it ran.
    private func inTurn(_ work: @escaping @MainActor () async -> Void) async {
        let task = Task { [lastWork] in
            await lastWork?.value
            await adopt()
            await work()
        }
        lastWork = task
        await task.value
    }

    /// Take up where the last process left off, unless that is done.
    private func adopt() async {
        guard !hasAdopted else { return }
        // Before the session exists, because a transfer it holds may be waiting
        // for a certificate only the registry can vouch for.
        _ = try? await servers.restore()
        if !isListening {
            isListening = true
            listen()
        }
        let running = await session.running()
        // Unreadable now, as before the device is first unlocked, is no reason
        // to give anything up: the next piece of work asks again.
        guard let held = try? await downloads.downloads() else { return }
        hasAdopted = true
        records = held

        let wanted = Set(held.flatMap(\.itemIds))
        let unwanted = Set(running.map(\.itemId)).subtracting(wanted)
        if !unwanted.isEmpty { await session.cancel(itemIds: unwanted) }

        var reports: [TransferReport] = []
        for transfer in running where wanted.contains(transfer.itemId) {
            active[transfer.itemId] = transfer.id
            reports.append(report(transfer, .downloading))
        }
        for record in held {
            for itemId in record.itemIds where active[itemId] == nil {
                if let url = files.url(for: itemId) {
                    if record.state != .completed { reports.append(completed(itemId, at: url)) }
                } else if record.state != .paused && record.state != .failed {
                    // Nothing is fetching it. Not begun again here: the news of
                    // how it ended, and what to continue it from, can still be
                    // on its way.
                    reports.append(stopped(itemId, .paused))
                }
            }
        }
        await report(reports)
    }

    private func listen() {
        Task { [weak self, events = session.events] in
            for await event in events {
                await self?.receive(event)
            }
        }
    }

    // MARK: - Transfers

    /// Fetch every item of `record` that is neither here nor on its way.
    private func transfer(_ record: DownloadRecord) async {
        var reports: [TransferReport] = []
        for item in record.items where active[item.id] == nil {
            if let url = files.url(for: item.id) {
                reports.append(completed(item.id, at: url))
            } else {
                reports.append(begin(item, of: record))
            }
        }
        await report(reports)
    }

    /// Set off a transfer of `item`: from what the last one left, or from its
    /// first byte where that left nothing.
    private func begin(_ item: DownloadItem, of record: DownloadRecord) -> TransferReport {
        if let resumeData = files.resumeData(for: item.id) {
            let id = session.resume(from: resumeData, itemId: item.id)
            files.dropResumeData(for: item.id)
            active[item.id] = id
            continued.insert(id)
            return stopped(item.id, .queued, receivedBytes: reported[item.id]?.downloadedBytes ?? 0)
        }

        // Asked for each time: a session is replaced by the next sign-in, and
        // the server need not be the active one.
        let config: ServerHttpConfig
        do {
            config = try downloads.downloadConfig(serverId: record.serverId)
        } catch {
            return stopped(item.id, .failed, message: BeamFailure.from(error).message)
        }
        guard let url = URL(string: item.url) else {
            return stopped(
                item.id,
                .failed,
                message: "The server gave an address that cannot be downloaded."
            )
        }
        var request = URLRequest(url: url)
        request.allowsCellularAccess = allowsCellular
        for (name, value) in config.headers {
            request.setValue(value, forHTTPHeaderField: name)
        }
        active[item.id] = session.start(request, itemId: item.id)
        return stopped(item.id, .queued)
    }

    private func receive(_ event: DownloadEvent) async {
        if case .progressed(let transfer) = event, !isWorthReporting(transfer) { return }
        await inTurn { [self] in await handle(event) }
    }

    private func handle(_ event: DownloadEvent) async {
        switch event {
        case .progressed(let transfer):
            guard active[transfer.itemId] == transfer.id else { return }
            await report([report(transfer, .downloading)])

        case .finished(let transfer):
            // Whatever could not be read may still want it.
            guard hasAdopted else { return }
            guard holder(of: transfer.itemId) != nil else {
                // Removed as it finished: its bytes must not outlive it.
                files.remove(transfer.itemId)
                return
            }
            if let other = active[transfer.itemId], other != transfer.id {
                await session.cancel(itemIds: [transfer.itemId])
            }
            active[transfer.itemId] = nil
            files.dropResumeData(for: transfer.itemId)
            await report([report(transfer, .completed)])

        case .stopped(let transfer, let stop, let resumeData):
            await handle(stop, of: transfer, resumeData: resumeData)

        case .caughtUp:
            let waiting = whenCaughtUp
            whenCaughtUp = []
            for completion in waiting { completion() }
        }
    }

    private func handle(
        _ stop: DownloadStop,
        of transfer: DownloadTransfer,
        resumeData: Data?
    ) async {
        let itemId = transfer.itemId
        let holder = holder(of: itemId)
        // Old news, where another transfer has taken over from it.
        guard active[itemId] == nil || active[itemId] == transfer.id,
            holder != nil || !hasAdopted,
            files.url(for: itemId) == nil
        else { return }
        let wasActive = active.removeValue(forKey: itemId) != nil
        let wasContinued = continued.remove(transfer.id) != nil

        if let resumeData {
            files.keep(resumeData, for: itemId)
        } else if wasContinued, wasActive, stop != .cancelled, let holder,
            let item = holder.items.first(where: { $0.id == itemId })
        {
            // What was left could not be continued from: the file changed on
            // the server, the session it holds has ended, or the system threw
            // the bytes away. A new request is the one way left to get it.
            await report([begin(item, of: holder)])
            return
        }
        let received = resumeData == nil ? 0 : transfer.receivedBytes
        switch stop {
        case .cancelled:
            // The pause that did this has reported it. Otherwise the system
            // did, as it does to every transfer when the viewer quits the app.
            if wasActive || resumeData != nil {
                await report([stopped(itemId, .paused, receivedBytes: received)])
            }
        case .refused(let status):
            await report([
                stopped(itemId, .failed, message: Self.explanation(ofStatus: status))
            ])
        case .failed(let message):
            await report([
                stopped(itemId, .failed, receivedBytes: received, message: message)
            ])
        }
    }

    private static func explanation(ofStatus status: Int) -> String {
        switch status {
        case 401: "Your session has expired. Sign in again, then retry."
        case 403: "You do not have access to this file."
        case 404: "The file is no longer in the library."
        case 409: "An administrator stopped this download."
        default: "The server had a problem (\(status)). Try again shortly."
        }
    }

    private func holder(of itemId: String) -> DownloadRecord? {
        records.first { $0.itemIds.contains(itemId) }
    }

    /// Forget the downloads `removal` answers, and everything held for them.
    private func forget(
        _ removal: @escaping @MainActor () async throws -> [DownloadRecord]
    ) async {
        await inTurn { [self] in
            let removed: [DownloadRecord]
            do {
                removed = try await removal()
            } catch {
                failureMessage = BeamFailure.from(error).message
                return
            }
            guard !removed.isEmpty else { return }
            let itemIds = Set(removed.flatMap(\.itemIds))
            await session.cancel(itemIds: itemIds)
            for itemId in itemIds {
                active[itemId] = nil
                reported[itemId] = nil
                unsent[itemId] = nil
                files.remove(itemId)
            }
            let fileIds = Set(removed.map(\.fileId))
            records.removeAll { fileIds.contains($0.fileId) }
        }
    }

    // MARK: - Reports

    /// Whether `transfer` has moved far enough since it was last reported.
    ///
    /// The core writes the record down on every report, and the system has news
    /// many times a second.
    private func isWorthReporting(_ transfer: DownloadTransfer) -> Bool {
        guard let last = reported[transfer.itemId], last.state == .downloading,
            transfer.receivedBytes >= last.downloadedBytes
        else { return true }
        let step = max(1_048_576, (transfer.totalBytes ?? 0) / 200)
        return transfer.receivedBytes - last.downloadedBytes >= step
    }

    private func report(_ transfer: DownloadTransfer, _ state: DownloadState) -> TransferReport {
        TransferReport(
            itemId: transfer.itemId,
            state: state,
            downloadedBytes: transfer.receivedBytes,
            totalBytes: transfer.totalBytes,
            failureMessage: nil
        )
    }

    private func completed(_ itemId: String, at url: URL) -> TransferReport {
        let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize
        return TransferReport(
            itemId: itemId,
            state: .completed,
            downloadedBytes: UInt64(size ?? 0),
            totalBytes: size.map(UInt64.init),
            failureMessage: nil
        )
    }

    /// An item whose bytes are not moving.
    private func stopped(
        _ itemId: String,
        _ state: DownloadState,
        receivedBytes: UInt64 = 0,
        message: String? = nil
    ) -> TransferReport {
        TransferReport(
            itemId: itemId,
            state: state,
            downloadedBytes: receivedBytes,
            totalBytes: reported[itemId]?.totalBytes,
            failureMessage: message
        )
    }

    private func report(_ reports: [TransferReport]) async {
        for report in reports {
            unsent[report.itemId] = report
            reported[report.itemId] = report
        }
        guard !unsent.isEmpty else { return }
        // One the core could not write down goes with the next. The one that
        // matters most, that a file is here, is also read off the disk at the
        // next launch.
        guard let updated = try? await downloads.reportTransfers(Array(unsent.values)) else {
            return
        }
        unsent = [:]
        records = updated
    }
}

/// One thing a plan says to fetch.
struct DownloadItem: Equatable {
    let id: String
    let url: String
}

extension DownloadRecord {
    /// Everything its plan says to fetch: each part, then each subtitle file.
    var items: [DownloadItem] {
        plan.parts.map { DownloadItem(id: $0.fileId, url: $0.downloadUrl) }
            + plan.subtitles.map { DownloadItem(id: $0.sidecarId, url: $0.url) }
    }

    /// The id of each of ``items``.
    var itemIds: [String] { items.map(\.id) }
}
