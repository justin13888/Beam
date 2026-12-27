import Foundation

@testable import BeamPlayback

/// The system's side of downloads: transfers that move when a test says so,
/// and that outlive the coordinator which began them.
///
/// Hand the same one to a second coordinator, through ``relaunched()``, for
/// what an app finds after it was ended.
@MainActor
final class FakeDownloadSession: DownloadSession {
    /// A transfer that was begun, and how.
    struct Begun {
        let itemId: String
        /// The request, where it was a new one.
        var request: URLRequest?
        /// What it continued from, where it was not.
        var resumeData: Data?
    }

    /// Everything begun, in order, over every launch.
    private(set) var begun: [Begun] = []
    /// What pausing an item leaves to continue it from.
    var resumeDataByItem: [String: Data] = [:]

    let events: AsyncStream<DownloadEvent>
    private let sink: AsyncStream<DownloadEvent>.Continuation
    private let files: DownloadFiles
    private var transfers: [DownloadTransfer]
    private var lastId: Int

    /// A system with nothing under way.
    init(files: DownloadFiles) {
        self.files = files
        (events, sink) = AsyncStream.makeStream(of: DownloadEvent.self)
        transfers = []
        lastId = 0
    }

    private init(after last: FakeDownloadSession) {
        files = last.files
        (events, sink) = AsyncStream.makeStream(of: DownloadEvent.self)
        begun = last.begun
        transfers = last.transfers
        lastId = last.lastId
    }

    /// The same transfers, as the next launch of the app finds them.
    func relaunched() -> FakeDownloadSession {
        FakeDownloadSession(after: self)
    }

    /// The items being fetched.
    var underWay: [String] { transfers.map(\.itemId) }

    func running() async -> [DownloadTransfer] { transfers }

    func start(_ request: URLRequest, itemId: String) -> Int {
        begin(Begun(itemId: itemId, request: request))
    }

    func resume(from resumeData: Data, itemId: String) -> Int {
        begin(Begun(itemId: itemId, resumeData: resumeData))
    }

    func pause(itemId: String) async -> Data? {
        guard let index = transfers.firstIndex(where: { $0.itemId == itemId }) else { return nil }
        let transfer = transfers.remove(at: index)
        let resumeData = resumeDataByItem[itemId]
        sink.yield(.stopped(transfer, .cancelled, resumeData: resumeData))
        return resumeData
    }

    func cancel(itemIds: Set<String>) async {
        for transfer in transfers where itemIds.contains(transfer.itemId) {
            sink.yield(.stopped(transfer, .cancelled, resumeData: nil))
        }
        transfers.removeAll { itemIds.contains($0.itemId) }
    }

    /// Let `bytes` of an item arrive, of `total`.
    func receive(_ bytes: UInt64, of total: UInt64?, for itemId: String) {
        guard let index = transfers.firstIndex(where: { $0.itemId == itemId }) else { return }
        transfers[index].receivedBytes = bytes
        transfers[index].totalBytes = total
        sink.yield(.progressed(transfers[index]))
    }

    /// Let all of an item arrive.
    func finish(_ itemId: String) throws {
        guard let transfer = take(itemId) else { return }
        try deliver(transfer)
    }

    /// Let all of an item arrive though its transfer was cancelled, as when the
    /// two crossed.
    func finishLate(_ itemId: String) throws {
        try deliver(DownloadTransfer(id: lastId, itemId: itemId))
    }

    private func deliver(_ transfer: DownloadTransfer) throws {
        let arrived = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try Data("film".utf8).write(to: arrived)
        try files.store(arrived, as: transfer.itemId, fileName: "film.mp4")
        sink.yield(.finished(transfer))
    }

    /// End an item's transfer early.
    func end(_ itemId: String, _ stop: DownloadStop, resumeData: Data? = nil) {
        guard let transfer = take(itemId) else { return }
        sink.yield(.stopped(transfer, stop, resumeData: resumeData))
    }

    /// Say that there is no more news from while the app was suspended.
    func catchUp() {
        sink.yield(.caughtUp)
    }

    private func take(_ itemId: String) -> DownloadTransfer? {
        transfers.firstIndex { $0.itemId == itemId }.map { transfers.remove(at: $0) }
    }

    private func begin(_ transfer: Begun) -> Int {
        lastId += 1
        begun.append(transfer)
        transfers.append(DownloadTransfer(id: lastId, itemId: transfer.itemId))
        return lastId
    }
}
