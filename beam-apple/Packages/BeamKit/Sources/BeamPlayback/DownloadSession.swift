import BeamCore
import BeamFFI
import Foundation

/// One item of a download on its way: a part, or a subtitle file.
struct DownloadTransfer: Equatable, Sendable {
    /// Tells this transfer from another of the same item, for as long as the
    /// system keeps either.
    let id: Int
    /// The item, by the id the core's plan gives it.
    let itemId: String
    /// Bytes of the item so far, those from before it was resumed included.
    var receivedBytes: UInt64 = 0
    /// The item's size, once the server has said.
    var totalBytes: UInt64?
}

/// What becomes of a transfer.
enum DownloadEvent: Equatable, Sendable {
    /// More of it has arrived.
    case progressed(DownloadTransfer)
    /// All of it has arrived, and is where ``DownloadFiles`` keeps it.
    case finished(DownloadTransfer)
    /// It ended early. `resumeData` is what it can be continued from.
    case stopped(DownloadTransfer, DownloadStop, resumeData: Data?)
    /// Everything that happened while the app was suspended has been said.
    case caughtUp
}

/// Why a transfer ended early.
enum DownloadStop: Equatable, Sendable {
    /// Cancelled: by this app, or by the system when the viewer quit it.
    case cancelled
    /// The server answered with a status that is not the file.
    case refused(status: Int)
    /// Anything else, in words for a person.
    case failed(String)
}

/// What moves the bytes: `URLSession`, or a test's stand-in for it.
///
/// Transfers outlive the app, so a new process finds them in ``running()``
/// rather than having started them.
@MainActor
protocol DownloadSession: AnyObject {
    /// What becomes of every transfer, in order. For one reader.
    var events: AsyncStream<DownloadEvent> { get }
    /// Every transfer under way, whichever process started it.
    func running() async -> [DownloadTransfer]
    /// Fetch `request` as `itemId`, answering the transfer's id.
    func start(_ request: URLRequest, itemId: String) -> Int
    /// Continue `itemId` from what an earlier transfer of it left.
    func resume(from resumeData: Data, itemId: String) -> Int
    /// End a transfer so that it can be continued. `nil` where it cannot be.
    func pause(itemId: String) async -> Data?
    /// End every transfer of `itemIds`, for good.
    func cancel(itemIds: Set<String>) async
}

/// Downloads over `URLSession`'s background configuration, which carries on
/// while the app is suspended and starts it again when there is news.
@MainActor
final class BackgroundDownloadSession: DownloadSession {
    /// The system keeps transfers under this name between launches.
    nonisolated static let identifier = "net.justinchung.beam.downloads"

    let events: AsyncStream<DownloadEvent>

    private let delegate: DownloadDelegate
    // The system allows one session per identifier, and making it is what sets
    // off the events held since the last launch.
    private lazy var session: URLSession = {
        let configuration = URLSessionConfiguration.background(withIdentifier: Self.identifier)
        configuration.isDiscretionary = false
        configuration.sessionSendsLaunchEvents = true
        // The session cookie is a header on each request, by server.
        configuration.httpShouldSetCookies = false
        return URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
    }()

    init(files: DownloadFiles, trust: DownloadTrust) {
        let (events, sink) = AsyncStream.makeStream(of: DownloadEvent.self)
        self.events = events
        self.delegate = DownloadDelegate(files: files, trust: trust, sink: sink)
    }

    func running() async -> [DownloadTransfer] {
        await session.allTasks.compactMap { task in
            // Made, but the app ended before it was set going.
            if task.state == .suspended { task.resume() }
            return DownloadTransfer(task)
        }
    }

    func start(_ request: URLRequest, itemId: String) -> Int {
        begin(session.downloadTask(with: request), itemId: itemId)
    }

    func resume(from resumeData: Data, itemId: String) -> Int {
        begin(session.downloadTask(withResumeData: resumeData), itemId: itemId)
    }

    func pause(itemId: String) async -> Data? {
        let tasks = await session.allTasks
        guard
            let task = tasks.first(where: { $0.taskDescription == itemId })
                as? URLSessionDownloadTask
        else { return nil }
        return await withCheckedContinuation { continuation in
            task.cancel(byProducingResumeData: { continuation.resume(returning: $0) })
        }
    }

    func cancel(itemIds: Set<String>) async {
        for task in await session.allTasks {
            guard let itemId = task.taskDescription, itemIds.contains(itemId) else { continue }
            task.cancel()
        }
    }

    private func begin(_ task: URLSessionDownloadTask, itemId: String) -> Int {
        // The only field that is still there after a relaunch.
        task.taskDescription = itemId
        task.resume()
        return task.taskIdentifier
    }
}

extension DownloadTransfer {
    /// What `task` has got to, or `nil` where this app did not name it.
    init?(_ task: URLSessionTask) {
        guard let itemId = task.taskDescription else { return nil }
        self.init(
            id: task.taskIdentifier,
            itemId: itemId,
            receivedBytes: UInt64(max(0, task.countOfBytesReceived)),
            totalBytes: Self.size(task.countOfBytesExpectedToReceive)
        )
    }

    /// `URLSession` says it does not know a size with a negative or no number.
    fileprivate static func size(_ expected: Int64) -> UInt64? {
        expected > 0 ? UInt64(expected) : nil
    }
}

/// Where downloads are on disk: a file for each finished item, and what each
/// stopped one can be continued from.
struct DownloadFiles: Sendable {
    let directory: URL

    private var resumeDirectory: URL {
        directory.appendingPathComponent(".resume", isDirectory: true)
    }

    /// The finished file of an item, or `nil` when there is none.
    ///
    /// Named by the item rather than by the server's name for it, which two
    /// titles can share.
    func url(for itemId: String) -> URL? {
        let name = Self.name(for: itemId)
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        return names.first { ($0 as NSString).deletingPathExtension == name }
            .map { directory.appendingPathComponent($0) }
    }

    /// Take the bytes at `location` as `itemId`'s.
    ///
    /// - Parameter fileName: the server's name for the file. Its extension is
    ///   kept, because AVFoundation tells what a file on disk is by it.
    func store(_ location: URL, as itemId: String, fileName: String?) throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        remove(itemId)
        let fileExtension = ((fileName ?? "") as NSString).pathExtension
        let isPlain = fileExtension.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) }
        let name = Self.name(for: itemId)
        let destination = directory.appendingPathComponent(
            isPlain && !fileExtension.isEmpty ? "\(name).\(fileExtension)" : name
        )
        try FileManager.default.moveItem(at: location, to: destination)
        Self.excludeFromBackup(destination)
    }

    /// What a stopped item can be continued from.
    func resumeData(for itemId: String) -> Data? {
        try? Data(contentsOf: resumeURL(for: itemId))
    }

    /// Keep what a stopped item can be continued from.
    ///
    /// It holds the request that was made, session cookie included, so it is
    /// protected like the system's own copy and stays out of backups.
    func keep(_ resumeData: Data, for itemId: String) {
        let url = resumeURL(for: itemId)
        try? FileManager.default.createDirectory(
            at: resumeDirectory,
            withIntermediateDirectories: true
        )
        try? resumeData.write(
            to: url,
            options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication]
        )
        Self.excludeFromBackup(url)
    }

    /// Forget what an item could be continued from.
    func dropResumeData(for itemId: String) {
        try? FileManager.default.removeItem(at: resumeURL(for: itemId))
    }

    /// Delete everything held for an item.
    func remove(_ itemId: String) {
        dropResumeData(for: itemId)
        if let url = url(for: itemId) { try? FileManager.default.removeItem(at: url) }
    }

    private func resumeURL(for itemId: String) -> URL {
        resumeDirectory.appendingPathComponent(Self.name(for: itemId))
    }

    /// The id as one path component, with no extension. A server chooses it.
    private static func name(for itemId: String) -> String {
        let plain = CharacterSet(
            charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        )
        return itemId.addingPercentEncoding(withAllowedCharacters: plain) ?? "_"
    }

    /// A download is the viewer's choice, so the system may not evict it, and
    /// there is no reason to upload a film the server already has.
    private static func excludeFromBackup(_ url: URL) {
        var url = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? url.setResourceValues(values)
    }
}

/// The certificates a transfer accepts: those the viewer accepts now, for any
/// server this device knows.
///
/// Read from the registry each time and never copied, so it covers a transfer
/// begun before a relaunch, and a removed server's certificates stop counting.
struct DownloadTrust: Sendable {
    let servers: any ServerRepository

    /// The fingerprints the viewer accepted for the servers at `host`.
    func fingerprints(acceptedFor host: String) -> [String] {
        let known = (try? servers.listServers()) ?? []
        let atHost = known.filter { server in
            URL(string: server.baseUrl)?.host()?.lowercased() == host.lowercased()
        }
        return atHost.flatMap { server in
            (try? servers.trustedCertificates(serverId: server.id)) ?? []
        }
    }

    /// The credential to answer with, where the device or the viewer accepts
    /// the certificate for the server that presented it.
    func evaluate(_ challenge: URLAuthenticationChallenge) -> URLCredential? {
        let host = challenge.protectionSpace.host
        let evaluator = CertificateTrustEvaluator(
            trustedFingerprints: fingerprints(acceptedFor: host),
            pinnedHost: host
        )
        return evaluator.evaluate(challenge)
    }
}

/// Turns `URLSession`'s callbacks into ``DownloadEvent``s.
final class DownloadDelegate: NSObject, URLSessionDownloadDelegate, Sendable {
    private let files: DownloadFiles
    private let trust: DownloadTrust
    private let sink: AsyncStream<DownloadEvent>.Continuation

    init(
        files: DownloadFiles,
        trust: DownloadTrust,
        sink: AsyncStream<DownloadEvent>.Continuation
    ) {
        self.files = files
        self.trust = trust
        self.sink = sink
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        finished(downloadTask, response: downloadTask.response, at: location)
    }

    /// Keep what arrived, if it is the file.
    ///
    /// The system deletes `location` as soon as this returns, and may suspend
    /// the app soon after, so the file goes to its place here and now.
    func finished(_ task: URLSessionTask, response: URLResponse?, at location: URL) {
        guard var transfer = DownloadTransfer(task) else { return }
        // An error page downloads as well as a film does.
        if let status = (response as? HTTPURLResponse)?.statusCode,
            !(200..<300).contains(status)
        {
            sink.yield(.stopped(transfer, .refused(status: status), resumeData: nil))
            return
        }
        do {
            let size = try location.resourceValues(forKeys: [.fileSizeKey]).fileSize
            try files.store(location, as: transfer.itemId, fileName: response?.suggestedFilename)
            if let size {
                transfer.receivedBytes = UInt64(size)
                transfer.totalBytes = UInt64(size)
            }
            sink.yield(.finished(transfer))
        } catch {
            sink.yield(
                .stopped(transfer, .failed(error.localizedDescription), resumeData: nil)
            )
        }
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        progressed(downloadTask, received: totalBytesWritten, expected: totalBytesExpectedToWrite)
    }

    func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didResumeAtOffset fileOffset: Int64,
        expectedTotalBytes: Int64
    ) {
        progressed(downloadTask, received: fileOffset, expected: expectedTotalBytes)
    }

    private func progressed(_ task: URLSessionTask, received: Int64, expected: Int64) {
        guard var transfer = DownloadTransfer(task) else { return }
        transfer.receivedBytes = UInt64(max(0, received))
        transfer.totalBytes = DownloadTransfer.size(expected)
        sink.yield(.progressed(transfer))
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        guard let error = error as NSError?, let transfer = DownloadTransfer(task) else { return }
        let isCancelled = error.domain == NSURLErrorDomain && error.code == NSURLErrorCancelled
        sink.yield(
            .stopped(
                transfer,
                isCancelled ? .cancelled : .failed(error.localizedDescription),
                resumeData: error.userInfo[NSURLSessionDownloadTaskResumeData] as? Data
            )
        )
    }

    #if !os(macOS)
    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        sink.yield(.caughtUp)
    }
    #endif

    func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard let credential = trust.evaluate(challenge) else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        completionHandler(.useCredential, credential)
    }
}
